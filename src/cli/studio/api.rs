//! Studio routes. Every computation goes through the public library, so the
//! page shows the same numbers as the command line.

use serde_json::{json, Value};
use spectra_sim::report::scenario_validity_ledger;
use spectra_sim::viz::{
    constellation_svg, reassigned_spectrogram_svg, spectrogram_svg, spectrum_svg,
};
use spectra_sim::TerrainGrid;
use spectra_sim::{
    buildings_from_geojson, run_coverage, run_cuas, run_scene, run_sigint, BuildingMaterial,
    Result, Scenario, SimError,
};

use super::http::Request;
use crate::cli::examples;

/// Largest capture the studio generates, to keep the page responsive.
const MAX_STUDIO_SAMPLES: usize = 1 << 20;
const FFT_LEN: usize = 256;
/// Longest scene for which a spectrum is drawn at every step.
const MAX_STUDIO_SPECTRA: usize = 200;
/// Height given to imported buildings without one.
const DEFAULT_BUILDING_HEIGHT_M: f64 = 6.0;
const MAX_STUDIO_POINTS: usize = 40_000;

const INDEX_HTML: &str = include_str!("ui/index.html");
const APP_JS: &str = include_str!("ui/app.js");
const MAP_JS: &str = include_str!("ui/map.js");
const OBSTACLES_JS: &str = include_str!("ui/obstacles.js");
// MapLibre GL JS, see `ui/vendor/README.txt`.
const MAPLIBRE_JS: &str = include_str!("ui/vendor/maplibre-gl-csp.js");
const MAPLIBRE_WORKER_JS: &str = include_str!("ui/vendor/maplibre-gl-csp-worker.js");
const MAPLIBRE_CSS: &str = include_str!("ui/vendor/maplibre-gl.css");
const STYLE_CSS: &str = include_str!("ui/style.css");

pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

fn json_response(status: u16, value: &Value) -> Response {
    Response {
        status,
        content_type: "application/json",
        body: value.to_string().into_bytes(),
    }
}

pub fn error_response(status: u16, message: &str) -> Response {
    json_response(status, &json!({ "error": message }))
}

fn asset(content_type: &'static str, body: &str) -> Response {
    Response {
        status: 200,
        content_type,
        body: body.as_bytes().to_vec(),
    }
}

/// Rejects requests that did not come from the studio page itself. The server
/// only listens on the loopback interface; the `Host` check blocks DNS
/// rebinding and the content type and `Origin` checks block other web pages.
fn refuse_foreign(request: &Request, port: u16) -> Option<Response> {
    let allowed = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !request
        .host
        .as_ref()
        .is_some_and(|host| allowed.contains(host))
    {
        return Some(error_response(403, "unexpected Host header"));
    }
    if request.method == "POST" {
        if let Some(origin) = &request.origin {
            if !allowed.iter().any(|a| *origin == format!("http://{a}")) {
                return Some(error_response(403, "unexpected Origin header"));
            }
        }
        if !request
            .content_type
            .as_ref()
            .is_some_and(|t| t.starts_with("application/json"))
        {
            return Some(error_response(415, "Content-Type must be application/json"));
        }
    }
    None
}

/// Embedded examples that are scenarios, not settings of another command.
fn is_scenario(name: &str) -> bool {
    name != "randomization" && !name.starts_with("micro_doppler")
}

pub fn handle(request: &Request, port: u16) -> Response {
    if let Some(refusal) = refuse_foreign(request, port) {
        return refusal;
    }
    let path = request.path.as_str();
    match (request.method.as_str(), path) {
        ("GET", "/") => asset("text/html; charset=utf-8", INDEX_HTML),
        ("GET", "/app.js") => asset("text/javascript; charset=utf-8", APP_JS),
        ("GET", "/map.js") => asset("text/javascript; charset=utf-8", MAP_JS),
        ("GET", "/maplibre-gl-csp.js") => asset("text/javascript; charset=utf-8", MAPLIBRE_JS),
        ("GET", "/maplibre-gl-csp-worker.js") => {
            asset("text/javascript; charset=utf-8", MAPLIBRE_WORKER_JS)
        }
        ("GET", "/maplibre-gl.css") => asset("text/css; charset=utf-8", MAPLIBRE_CSS),
        ("GET", "/obstacles.js") => asset("text/javascript; charset=utf-8", OBSTACLES_JS),
        ("GET", "/style.css") => asset("text/css; charset=utf-8", STYLE_CSS),
        ("GET", "/api/examples") => {
            // `randomization` configures `randomize`; it is not a scenario.
            let names: Vec<_> = examples::list()
                .into_iter()
                .filter(|name| is_scenario(name))
                .collect();
            json_response(200, &json!({ "examples": names }))
        }
        ("GET", _) if path.starts_with("/api/examples/") => {
            match examples::show(&path["/api/examples/".len()..]) {
                Ok(text) => asset("application/json", text),
                Err(error) => error_response(404, &error.to_string()),
            }
        }
        ("POST", "/api/run") => match run(&request.body) {
            Ok(value) => json_response(200, &value),
            Err(error) => error_response(400, &error.to_string()),
        },
        ("POST", "/api/buildings") => match import_buildings(&request.body) {
            Ok(value) => json_response(200, &value),
            Err(error) => error_response(400, &error.to_string()),
        },
        (_, "/" | "/app.js" | "/style.css" | "/api/run" | "/api/buildings" | "/api/examples") => {
            error_response(405, "method not allowed")
        }
        _ => error_response(404, "not found"),
    }
}

/// Puts the buildings of a GeoJSON file into a scenario, so that they enter
/// the results.
fn import_buildings(body: &[u8]) -> Result<Value> {
    #[derive(serde::Deserialize)]
    struct Request {
        scenario: Scenario,
        geojson: String,
        /// Ground heights under the scenario, when the relief is wanted too.
        terrain: Option<TerrainGrid>,
    }
    let Request {
        mut scenario,
        geojson,
        terrain,
    } = serde_json::from_slice(body)?;
    let imported = buildings_from_geojson(
        &scenario.origin,
        &geojson,
        DEFAULT_BUILDING_HEIGHT_M,
        BuildingMaterial::Concrete,
    )?;
    let count = imported.buildings.len();
    scenario.buildings = imported.buildings;
    if let Some(terrain) = terrain {
        scenario.drape_on_terrain(terrain)?;
    }
    let counted = scenario.use_obstacles();
    scenario.validate()?;
    Ok(json!({
        "scenario": scenario,
        "buildings": count,
        "default_heights": imported.default_heights,
        "skipped": imported.skipped,
        "counted": counted,
    }))
}

/// Runs every job the scenario declares.
fn run(body: &[u8]) -> Result<Value> {
    let scenario: Scenario = serde_json::from_slice(body)?;
    scenario.validate()?;
    if scenario.sigint_job.is_none()
        && scenario.cuas_job.is_none()
        && scenario.scene.is_none()
        && scenario.coverage.is_none()
    {
        return Err(SimError::InvalidArgument(
            "scenario declares no sigint_job, cuas_job, scene or coverage".into(),
        ));
    }
    let ledger = scenario_validity_ledger(&scenario);
    let mut out = json!({
        "validity": { "quality": ledger.quality(), "ledger": ledger },
    });

    if let Some(job) = &scenario.sigint_job {
        if job.samples > MAX_STUDIO_SAMPLES {
            return Err(SimError::DimensionLimit {
                actual: job.samples,
                max: MAX_STUDIO_SAMPLES,
            });
        }
        let run = run_sigint(&scenario)?;
        let capture = &run.simulation.capture;
        // Short captures use the longest power-of-two window that fits.
        let fft = FFT_LEN.min((capture.samples.len() + 1).next_power_of_two() / 2);
        let mut plots = json!({ "constellation": constellation_svg(capture, 4_000) });
        if fft >= 2 {
            plots["spectrum"] = Value::String(spectrum_svg(capture, fft)?);
            let hop = (fft / 8).max(1);
            plots["spectrogram"] = Value::String(spectrogram_svg(capture, fft, hop, 65_536)?);
            plots["reassigned_spectrogram"] =
                Value::String(reassigned_spectrogram_svg(capture, fft, hop, 65_536)?);
        }
        out["sigint"] = json!({
            "truth": run.simulation.truth,
            "output_sha256": run.manifest.output_sha256,
            "plots": plots,
        });
    }

    if scenario.cuas_job.is_some() {
        let run = run_cuas(&scenario)?;
        out["cuas"] = json!({
            "radar_truth": run.radar_measurement,
            "sensor_frame": run.recorded_scenario,
            "isac_truth": run.isac_measurement,
            "output_sha256": run.manifest.output_sha256,
        });
    }

    if let Some(spec) = &scenario.coverage {
        let points = spec
            .columns
            .saturating_mul(spec.rows)
            .saturating_mul(spec.heights_m().len());
        if points > MAX_STUDIO_POINTS {
            return Err(SimError::DimensionLimit {
                actual: points,
                max: MAX_STUDIO_POINTS,
            });
        }
        out["coverage"] = serde_json::to_value(run_coverage(&scenario)?)?;
    }

    if scenario.scene.is_some() {
        let run = run_scene(&scenario)?;
        let mut steps = run.steps;
        // The page gets a spectrum plot of each snapshot instead of its samples.
        let with_plots = steps.len() <= MAX_STUDIO_SPECTRA;
        let mut spectra = Vec::new();
        for step in &mut steps {
            if let Some(capture) = &mut step.capture {
                let fft = FFT_LEN.min((capture.iq.samples.len() + 1).next_power_of_two() / 2);
                if with_plots && fft >= 2 {
                    spectra.push(spectrum_svg(&capture.iq, fft)?);
                }
                capture.iq.samples.clear();
            }
        }
        out["scene"] = json!({
            "steps": steps,
            "spectra": spectra,
            "output_sha256": run.manifest.output_sha256,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(method: &str, path: &str, body: &[u8]) -> Request {
        Request {
            method: method.into(),
            path: path.into(),
            host: Some("127.0.0.1:80".into()),
            origin: None,
            content_type: Some("application/json".into()),
            body: body.to_vec(),
        }
    }

    #[test]
    fn refuses_foreign_hosts_origins_and_form_posts() {
        let mut rebinding = request("GET", "/api/examples", b"");
        rebinding.host = Some("attacker.example:80".into());
        assert_eq!(handle(&rebinding, 80).status, 403);

        let mut cross_site = request("POST", "/api/run", b"{}");
        cross_site.origin = Some("https://attacker.example".into());
        assert_eq!(handle(&cross_site, 80).status, 403);

        let mut form = request("POST", "/api/run", b"{}");
        form.content_type = Some("text/plain".into());
        assert_eq!(handle(&form, 80).status, 415);
    }

    #[test]
    fn every_embedded_scenario_runs() {
        for name in examples::list() {
            if !is_scenario(name) {
                continue;
            }
            let body = examples::show(name).expect("example");
            let response = handle(&request("POST", "/api/run", body.as_bytes()), 80);
            assert_eq!(response.status, 200, "{name}");
            let value: Value = serde_json::from_slice(&response.body).expect("json");
            assert!(["sigint", "cuas", "scene", "coverage"]
                .iter()
                .any(|k| value[*k].is_object()));
            assert!(value["validity"]["ledger"]["models"].is_array());
        }
    }

    #[test]
    fn invalid_scenarios_are_reported_not_run() {
        let response = handle(&request("POST", "/api/run", b"{\"schema_version\":1}"), 80);
        assert_eq!(response.status, 400);
    }
}
