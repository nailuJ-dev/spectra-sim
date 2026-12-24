//! Coverage map files: CSV, KML cells and single-band GeoTIFF rasters.

use std::fmt::Write as _;

use crate::export::enu_to_geo;
use crate::{CoverageMap, CoveragePoint, CoverageSpec, Origin, Result, SimError, Vec3};

/// Received power range of the KML colour ramp.
const KML_LOW_DBM: f64 = -120.0;
const KML_HIGH_DBM: f64 = -50.0;

/// One row per point that has a value.
pub fn coverage_csv(map: &CoverageMap) -> String {
    let mut out = String::from(
        "height_m,latitude_deg,longitude_deg,east_m,north_m,best_emitter_id,received_power_dbm,snr_db,sinr_db\n",
    );
    let size = map.columns * map.rows;
    for (height_m, p) in map
        .points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.as_ref().map(|p| (map.heights_m[i / size], p)))
    {
        // Writing to a string cannot fail.
        let _ = writeln!(
            out,
            "{height_m},{:.8},{:.8},{},{},{},{:.3},{:.3},{:.3}",
            p.latitude_deg,
            p.longitude_deg,
            p.position_enu_m.x,
            p.position_enu_m.y,
            // Identifiers hold no commas or line breaks once validated.
            p.best_emitter_id.replace([',', '\n', '\r'], " "),
            p.received_power_dbm,
            p.snr_db,
            p.sinr_db
        );
    }
    out
}

fn corner(origin: &Origin, east_m: f64, north_m: f64) -> Result<(f64, f64)> {
    let geo = enu_to_geo(
        origin,
        Vec3 {
            x: east_m,
            y: north_m,
            z: 0.0,
        },
    )?;
    Ok((geo.longitude_deg, geo.latitude_deg))
}

/// Blue (weak) through green to red (strong), as a KML `aabbggrr` colour.
fn kml_color(power_dbm: f64) -> String {
    let t = ((power_dbm - KML_LOW_DBM) / (KML_HIGH_DBM - KML_LOW_DBM)).clamp(0.0, 1.0);
    let channel = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (r, g, b) = (
        channel(2.0 * t - 1.0),
        channel(1.0 - (2.0 * t - 1.0).abs()),
        channel(1.0 - 2.0 * t),
    );
    format!("a0{b:02x}{g:02x}{r:02x}")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// One coloured square per point, from -120 dBm (blue) to -50 dBm (red), in
/// one folder per height, each square at that height above the ground.
pub fn coverage_kml(origin: &Origin, spec: &CoverageSpec, map: &CoverageMap) -> Result<String> {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<kml xmlns=\"http://www.opengis.net/kml/2.2\"><Document>\n",
    );
    let half = 0.5 * spec.spacing_m;
    for (index, height_m) in map.heights_m.iter().enumerate() {
        let _ = writeln!(out, "<Folder><name>{height_m} m above ground</name>");
        for p in map.layer(index).unwrap_or_default().iter().flatten() {
            let (x, y) = (p.position_enu_m.x, p.position_enu_m.y);
            let mut ring = String::new();
            for (dx, dy) in [
                (-1.0, -1.0),
                (1.0, -1.0),
                (1.0, 1.0),
                (-1.0, 1.0),
                (-1.0, -1.0),
            ] {
                let (lon, lat) = corner(origin, x + dx * half, y + dy * half)?;
                let _ = write!(ring, "{lon:.8},{lat:.8},{height_m} ");
            }
            let _ = writeln!(
                out,
                "<Placemark><name>{:.1} dBm</name><description>{} SNR {:.1} dB SINR {:.1} dB</description><Style><LineStyle><width>0</width></LineStyle><PolyStyle><color>{}</color></PolyStyle></Style><Polygon><altitudeMode>relativeToGround</altitudeMode><outerBoundaryIs><LinearRing><coordinates>{}</coordinates></LinearRing></outerBoundaryIs></Polygon></Placemark>",
                p.received_power_dbm,
                escape(&p.best_emitter_id),
                p.snr_db,
                p.sinr_db,
                kml_color(p.received_power_dbm),
                ring.trim_end()
            );
        }
        out.push_str("</Folder>\n");
    }
    out.push_str("</Document></kml>\n");
    Ok(out)
}

/// A GeoTIFF holding `value` of each point of one height as 32-bit floats,
/// `NaN` where there is none. Its reference system is a transverse Mercator projection of WGS 84
/// centred on the scenario origin with unit scale, which matches the local
/// East-North plane to a few centimetres within 10 km.
pub fn coverage_geotiff(
    origin: &Origin,
    spec: &CoverageSpec,
    map: &CoverageMap,
    layer: usize,
    value: impl Fn(&CoveragePoint) -> f64,
) -> Result<Vec<u8>> {
    let (columns, rows) = (map.columns, map.rows);
    let points = map.layer(layer).unwrap_or_default();
    if points.len() != columns * rows || columns != spec.columns || rows != spec.rows {
        return Err(SimError::InvalidArgument(
            "coverage map does not match its grid".into(),
        ));
    }
    // Pixel scale, and the outer north-west corner: points are pixel centres.
    let scale = [spec.spacing_m, spec.spacing_m, 0.0];
    let tiepoint = [
        0.0,
        0.0,
        0.0,
        spec.west_m - 0.5 * spec.spacing_m,
        spec.south_m + (rows as f64 - 0.5) * spec.spacing_m,
        0.0,
    ];
    // Natural origin longitude and latitude, false easting and northing, scale.
    let parameters = [origin.longitude_deg, origin.latitude_deg, 0.0, 0.0, 1.0];

    let mut pixels = Vec::with_capacity(columns * rows * 4);
    for row in (0..rows).rev() {
        for column in 0..columns {
            let v = points[row * columns + column]
                .as_ref()
                .map_or(f32::NAN, |p| value(p) as f32);
            pixels.extend_from_slice(&v.to_le_bytes());
        }
    }
    // Version 1.0, then (key, location, count, value or index) per key:
    // projected, pixel-is-area, on WGS 84 (4326), user-defined transverse
    // Mercator in metres with its parameters in the double tag.
    let geo_keys: [[u16; 4]; 13] = [
        [1, 1, 0, 12],
        [1024, 0, 1, 1],
        [1025, 0, 1, 1],
        [2048, 0, 1, 4326],
        [3072, 0, 1, 32767],
        [3074, 0, 1, 32767],
        [3075, 0, 1, 1],
        [3076, 0, 1, 9001],
        [3080, 34736, 1, 0],
        [3081, 34736, 1, 1],
        [3082, 34736, 1, 2],
        [3083, 34736, 1, 3],
        [3092, 34736, 1, 4],
    ];
    let doubles = |values: &[f64]| values.iter().flat_map(|v| v.to_le_bytes()).collect();

    const SHORT: u16 = 3;
    const LONG: u16 = 4;
    const ASCII: u16 = 2;
    const DOUBLE: u16 = 12;
    let long = |v: usize| (v as u32).to_le_bytes().to_vec();
    let short = |v: u16| v.to_le_bytes().to_vec();
    // Tags in increasing order, as TIFF requires.
    let tags: [(u16, u16, usize, Vec<u8>); 15] = [
        (256, LONG, 1, long(columns)),
        (257, LONG, 1, long(rows)),
        (258, SHORT, 1, short(32)),
        (259, SHORT, 1, short(1)),
        (262, SHORT, 1, short(1)),
        (273, LONG, 1, long(8)),
        (277, SHORT, 1, short(1)),
        (278, LONG, 1, long(rows)),
        (279, LONG, 1, long(pixels.len())),
        (339, SHORT, 1, short(3)),
        (33550, DOUBLE, 3, doubles(&scale)),
        (33922, DOUBLE, 6, doubles(&tiepoint)),
        (
            34735,
            SHORT,
            4 * geo_keys.len(),
            geo_keys
                .iter()
                .flatten()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
        ),
        (34736, DOUBLE, parameters.len(), doubles(&parameters)),
        (42113, ASCII, 4, b"nan\0".to_vec()),
    ];

    // Header, pixels, values longer than four bytes, then the directory.
    let mut out = b"II\x2a\x00\0\0\0\0".to_vec();
    out.extend_from_slice(&pixels);
    let mut entries = Vec::new();
    for (tag, kind, count, data) in tags {
        let mut field = [0_u8; 4];
        if data.len() <= 4 {
            field[..data.len()].copy_from_slice(&data);
        } else {
            field = (out.len() as u32).to_le_bytes();
            out.extend_from_slice(&data);
        }
        entries.extend_from_slice(&tag.to_le_bytes());
        entries.extend_from_slice(&kind.to_le_bytes());
        entries.extend_from_slice(&(count as u32).to_le_bytes());
        entries.extend_from_slice(&field);
    }
    let directory = out.len() as u32;
    out[4..8].copy_from_slice(&directory.to_le_bytes());
    out.extend_from_slice(&15_u16.to_le_bytes());
    out.extend_from_slice(&entries);
    out.extend_from_slice(&0_u32.to_le_bytes());
    Ok(out)
}
