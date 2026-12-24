"use strict";
// All values shown here are inserted with textContent or as image data, never
// as HTML, so scenario text cannot inject markup.

const $ = (id) => document.getElementById(id);
let scenario = null;
let selected = null; // {group, index}
let playback = null; // entity states of the scene step shown on the map
let map = null;

const GROUPS = [
  { key: "emitters", label: "Emitter", color: "#d35400" },
  { key: "receivers", label: "Receiver", color: "#1f77b4" },
  { key: "targets", label: "Target", color: "#2e8b57" },
];

function setStatus(text, isError = false) {
  $("status").textContent = text;
  $("status").classList.toggle("error", isError);
}

function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function objects() {
  if (!scenario) return [];
  return GROUPS.flatMap((group) =>
    (Array.isArray(scenario[group.key]) ? scenario[group.key] : [])
      .map((item, index) => ({ group, index, item }))
      .filter((o) => Number.isFinite(o.item?.state?.position_enu_m?.x) &&
                     Number.isFinite(o.item?.state?.position_enu_m?.y)));
}

function mapScene() {
  return {
    buildings: (Array.isArray(scenario?.buildings) ? scenario.buildings : [])
      .filter((b) => Array.isArray(b?.footprint_enu_m)),
    origin: Number.isFinite(scenario?.origin?.latitude_deg) &&
            Number.isFinite(scenario?.origin?.longitude_deg) ? scenario.origin : null,
    objects: objects().map(({ group, index, item }) => {
      const moved = playback?.find(
        (e) => e.kind === group.key.slice(0, -1) && e.id === item.id);
      const state = moved ? moved.state : item.state;
      const p = state.position_enu_m;
      const v = state.velocity_enu_mps;
      return {
        key: { group: group.key, index },
        position: [p.x, p.y, Number.isFinite(p.z) ? p.z : 0],
        velocity: v ? [v.x || 0, v.y || 0] : null,
        color: group.color,
        label: `${group.label}: ${item.id}`,
        selected: selected?.group === group.key && selected.index === index,
      };
    }),
  };
}

function draw(refit = false) {
  map?.show(mapScene(), refit);
}

const FIELDS = [
  ["state.position_enu_m.x", "East (m)"],
  ["state.position_enu_m.y", "North (m)"],
  ["state.position_enu_m.z", "Up (m)"],
  ["state.velocity_enu_mps.x", "East velocity (m/s)"],
  ["state.velocity_enu_mps.y", "North velocity (m/s)"],
  ["state.velocity_enu_mps.z", "Up velocity (m/s)"],
  ["state.yaw_deg", "Yaw (deg)"],
  ["center_frequency_hz", "Carrier (Hz)"],
  ["bandwidth_hz", "Bandwidth (Hz)"],
  ["tx_power_dbm", "Transmit power (dBm)"],
  ["sample_rate_hz", "Sample rate (Hz)"],
  ["noise_figure_db", "Noise figure (dB)"],
  ["rcs_m2", "Mean RCS (m\u00b2)"],
];

function lookup(item, path) {
  return path.split(".").reduce((node, key) => node?.[key], item);
}

function assign(item, path, value) {
  const keys = path.split(".");
  const last = keys.pop();
  lookup(item, keys.join("."))[last] = value;
}

function inspect() {
  const form = $("inspector");
  form.replaceChildren();
  const item = selected && scenario?.[selected.group]?.[selected.index];
  if (!item) return;
  const label = GROUPS.find((g) => g.key === selected.group).label;
  form.append(element("h2", `${label}: ${item.id}`));
  for (const [path, text] of FIELDS) {
    const value = lookup(item, path);
    if (typeof value !== "number") continue;
    const wrap = element("label", text);
    const input = element("input");
    input.type = "number";
    input.step = "any";
    input.value = value;
    input.addEventListener("change", () => {
      if (input.value === "" || !Number.isFinite(input.valueAsNumber)) return;
      assign(item, path, input.valueAsNumber);
      playback = null;
      writeJson();
      draw();
    });
    wrap.append(input);
    form.append(wrap);
  }
}

function writeJson() {
  $("json").value = JSON.stringify(scenario, null, 2);
}

function load(text) {
  scenario = JSON.parse(text);
  clearCoverage();
  selected = null;
  playback = null;
  writeJson();
  draw(true);
  inspect();
}

async function api(path, options) {
  const response = await fetch(path, options);
  const body = await response.json();
  if (!response.ok) throw new Error(body.error || response.statusText);
  return body;
}

function format(value) {
  if (value === null || value === undefined) return "\u2013";
  if (typeof value === "number") {
    return Number.isInteger(value) ? String(value) : String(Number(value.toPrecision(7)));
  }
  return typeof value === "object" ? JSON.stringify(value) : String(value);
}

function table(headers, rows) {
  const node = element("table");
  const head = node.createTHead().insertRow();
  for (const header of headers) head.append(element("th", header));
  const body = node.createTBody();
  for (const row of rows) {
    const line = body.insertRow();
    for (const cell of row) line.append(element("td", format(cell), typeof cell === "number" ? "num" : ""));
  }
  const wrap = element("div", undefined, "scroll");
  wrap.append(node);
  return wrap;
}

const properties = (title, object) => [
  element("h2", title),
  table(["Quantity", "Value"], Object.entries(object)),
];

function showResults(result, used) {
  const out = $("results");
  out.replaceChildren();
  if (result.sigint) {
    out.append(...properties("Signal truth", result.sigint.truth));
    for (const [name, svg] of Object.entries(result.sigint.plots)) {
      const image = element("img", undefined, "plot");
      image.alt = `${name} of the received samples`;
      image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
      out.append(image);
    }
    out.append(element("p", "Sample SHA-256"), element("code", result.sigint.output_sha256));
  }
  if (result.cuas) {
    const frame = result.cuas.sensor_frame.source.frame;
    const truth = result.cuas.radar_truth;
    const measured = frame.measurements;
    out.append(element("h2", "Radar: simulated measurement and truth"));
    out.append(table(["Quantity", "Measured", "Truth"],
      Object.entries(measured).map(([key, value]) =>
        [key, value, key === "rcs_proxy" ? truth.rcs_m2 : truth[key]])));
    if (result.cuas.isac_truth) {
      const { radar, ...isac } = result.cuas.isac_truth;
      out.append(...properties("ISAC waveform (noise-free)", isac));
    }
  }
  if (result.scene) showScene(out, result.scene);
  if (result.coverage) showCoverage(out, result.coverage, used);
}

const COVERAGE_QUANTITIES = [
  ["received_power_dbm", "Received power (dBm)"],
  ["snr_db", "SNR (dB)"],
  ["sinr_db", "SINR (dB)"],
];

// Blue (weakest of the map) through green to red (strongest).
function rampColor(t) {
  const channel = (v) => Math.round(255 * Math.min(1, Math.max(0, v)));
  return `rgb(${channel(2 * t - 1)}, ${channel(1 - Math.abs(2 * t - 1))}, ${channel(1 - 2 * t)})`;
}

function clearCoverage() {
  $("legend").hidden = true;
  map?.setCoverage(null);
}

// What stands between the two ends of a link in this computation.
function obstacleNote(used) {
  const buildings = used.buildings?.length ?? 0;
  const flat = (used.buildings ?? []).filter((b) => b.height_m === 5).length;
  const counted = `${buildings} scenario building${buildings === 1 ? "" : "s"}` +
    (flat ? ` (${flat} at 5 m, the map default for an unknown height)` : "");
  switch (used.propagation?.kind) {
    case "buildings":
      return `Obstacles: ${counted}${used.terrain ? " and terrain" : ", flat ground"}.`;
    case "itm":
      return `Obstacles: terrain (ITM)${buildings ? "; buildings are ignored" : ""}.`;
    default:
      return `No obstacles: the ${used.propagation?.kind} model ignores buildings and terrain.`;
  }
}

// The coverage is drawn on the map; the panel holds its settings.
function showCoverage(out, result, used) {
  const spec = used.coverage;
  const size = result.columns * result.rows;
  const field = (text, control) => {
    const label = element("label", text);
    label.append(control);
    return label;
  };
  const select = (options) => {
    const node = element("select");
    for (const [value, text] of options) {
      const option = element("option", text);
      option.value = value;
      node.append(option);
    }
    return node;
  };
  const quantity = select(COVERAGE_QUANTITIES);
  const level = select(result.heights_m.map((h, i) => [i, `${format(h)} m above ground`]));
  const threshold = element("input");
  threshold.type = "range";
  const shown = element("span");
  const note = element("p", "Choose the 3D view to see the volume of the cells at or above the threshold.");

  let first = true;
  const update = (event) => {
    const values = result.heights_m.map((_, l) =>
      result.points.slice(l * size, (l + 1) * size).map((p) => (p ? p[quantity.value] : null)));
    const all = values.flat().filter((v) => v !== null);
    const low = all.reduce((a, b) => Math.min(a, b), Infinity);
    const high = all.reduce((a, b) => Math.max(a, b), -Infinity);
    if (!event || event.target === quantity) {
      threshold.min = Math.floor(low);
      threshold.max = Math.ceil(high);
      // Start with the strongest third visible.
      threshold.value = Math.round([...all].sort((a, b) => a - b)[Math.floor(all.length * 0.67)] ?? low);
    }
    const title = COVERAGE_QUANTITIES.find(([key]) => key === quantity.value)[1];
    shown.textContent = `3D volume: ${threshold.value} and above`;
    const bar = element("span", undefined, "ramp");
    $("legend").replaceChildren(
      element("strong", spec.emitter_id
        ? `Reception of ${spec.receiver_id}` : "Emission coverage"),
      element("span", `${title}, ${format(result.heights_m[Number(level.value)])} m`),
      bar, element("span", `${format(Math.round(low))} to ${format(Math.round(high))}`),
      element("small", obstacleNote(used)));
    $("legend").hidden = false;
    map?.setCoverage({
      grid: { west: spec.west_m, south: spec.south_m, spacing: spec.spacing_m,
              columns: result.columns, rows: result.rows },
      heights: result.heights_m,
      values,
      layer: Number(level.value),
      threshold: Number(threshold.value),
      color: (v) => rampColor((v - low) / Math.max(high - low, 1e-9)),
    }, first);
    first = false;
  };
  for (const control of [quantity, level]) control.addEventListener("change", update);
  threshold.addEventListener("change", update);
  out.append(element("h2", "Coverage on the map"),
    element("p", spec.emitter_id
      ? `Each cell: power received by ${spec.receiver_id} from ${spec.emitter_id} placed there.`
      : "Each cell: the best server received there."),
    field("Quantity", quantity), field("Height", level), field("", threshold), shown, note,
    element("p", "Cells without a value are indoors or at the other end of the link."));
  update();
}

function showScene(out, scene) {
  out.append(element("h2", "Scene"));
  const label = element("label");
  const time = element("span");
  const slider = element("input");
  slider.type = "range";
  slider.min = 0;
  slider.max = scene.steps.length - 1;
  slider.value = 0;
  label.append(time, slider);
  const view = element("div");
  const play = element("button", "Play");
  play.type = "button";
  let timer = null;
  play.addEventListener("click", () => {
    if (timer) {
      clearInterval(timer);
      timer = null;
      play.textContent = "Play";
      return;
    }
    play.textContent = "Pause";
    timer = setInterval(() => {
      if (!slider.isConnected) return clearInterval(timer);
      slider.value = (Number(slider.value) + 1) % scene.steps.length;
      render();
    }, 500);
  });
  const render = () => {
    playback = scene.steps[Number(slider.value)].entities;
    draw();
    const step = scene.steps[Number(slider.value)];
    time.textContent = `Time ${format(step.t_s)} s `;
    view.replaceChildren(
      element("h2", "Links"),
      table(["Emitter", "Receiver", "Distance (m)", "Power (dBm)", "SNR (dB)", "SINR (dB)", "Doppler (Hz)"],
        step.links.map((l) => [l.emitter_id, l.receiver_id, l.distance_m,
          l.received_power_dbm, l.snr_db, l.sinr_db, l.doppler_hz])),
      element("h2", "Radar measurements"),
      table(["Sensor", "Target", "Range (m)", "Azimuth (deg)", "Radial velocity (m/s)", "SNR (dB)", "Detected"],
        step.detections.map((d) => [d.sensor_id, d.target_id, d.measured.range_m,
          d.measured.azimuth_deg, d.measured.radial_velocity_mps, d.measured.snr_db,
          d.detection ? (d.detection.detected ? "yes" : "no") : "-"])));
    const spectrum = scene.spectra[Number(slider.value)];
    if (spectrum) {
      const image = element("img", undefined, "plot");
      image.alt = "Spectrum of the received samples";
      image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(spectrum)}`;
      view.prepend(element("h2", "Spectrum"), image);
    }
  };
  slider.addEventListener("input", render);
  render();
  out.append(label, play, view, element("p", "Scene SHA-256"), element("code", scene.output_sha256));
}

function showValidity(validity) {
  const out = $("validity");
  out.replaceChildren(element("h2", `Overall quality: ${validity.quality.toUpperCase()}`));
  out.append(table(["Model", "Maturity", "Reference"],
    validity.ledger.models.map((m) => [m.name, m.maturity, m.reference])));
  out.append(table(["Severity", "Component", "Note"],
    validity.ledger.issues.map((i) => [i.severity, i.component, i.message])));
}

function showTab(name) {
  for (const button of document.querySelectorAll("nav button")) {
    button.classList.toggle("active", button.dataset.tab === name);
  }
  for (const tab of document.querySelectorAll(".tab")) {
    tab.classList.toggle("active", tab.id === name);
  }
}

async function run() {
  $("run").disabled = true;
  setStatus("Running\u2026");
  try {
    const body = $("json").value;
    const result = await api("/api/run", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body,
    });
    clearCoverage();
    showResults(result, JSON.parse(body));
    showValidity(result.validity);
    showTab("results");
    setStatus("Done");
  } catch (error) {
    setStatus(error.message, true);
  } finally {
    $("run").disabled = false;
  }
}

async function loadExample(name) {
  try {
    const response = await fetch(`/api/examples/${encodeURIComponent(name)}`);
    if (!response.ok) throw new Error(response.statusText);
    load(await response.text());
    setStatus(`Loaded ${name}`);
  } catch (error) {
    setStatus(error.message, true);
  }
}

$("json").addEventListener("change", () => {
  try {
    scenario = JSON.parse($("json").value);
    playback = null;
    draw();
    inspect();
    setStatus("");
  } catch (error) {
    setStatus(`Invalid JSON: ${error.message}`, true);
  }
});
$("open").addEventListener("change", async (event) => {
  const file = event.target.files[0];
  if (!file) return;
  try {
    load(await file.text());
    setStatus(`Opened ${file.name}`);
  } catch (error) {
    setStatus(`Invalid JSON: ${error.message}`, true);
  }
});
$("save").addEventListener("click", () => {
  const link = element("a");
  link.href = URL.createObjectURL(new Blob([$("json").value], { type: "application/json" }));
  link.download = "scenario.json";
  link.click();
  URL.revokeObjectURL(link.href);
});
$("run").addEventListener("click", run);
$("examples").addEventListener("change", (event) => loadExample(event.target.value));
for (const button of document.querySelectorAll("nav button")) {
  button.addEventListener("click", () => showTab(button.dataset.tab));
}
function startMap() {
  if (!window.maplibregl || !document.createElement("canvas").getContext("webgl2")) {
    $("map").textContent = "The map needs WebGL 2, which this browser does not provide.";
    return;
  }
  map = StudioMap.create($("map"), {
    onSelect(key) {
      selected = key;
      draw();
      inspect();
    },
    onMove(key, east, north) {
      selected = key;
      playback = null;
      const position = scenario[key.group][key.index].state.position_enu_m;
      position.x = Math.round(east * 10) / 10;
      position.y = Math.round(north * 10) / 10;
      writeJson();
      draw();
      inspect();
    },
  });
  const online = localStorage.getItem("studio-online") !== "false";
  $("online").checked = online;
  map.setOnline(online);
}

$("online").addEventListener("change", () => {
  localStorage.setItem("studio-online", String($("online").checked));
  map?.setOnline($("online").checked);
});
for (const button of document.querySelectorAll(".views [data-view]")) {
  button.addEventListener("click", () => {
    for (const other of document.querySelectorAll(".views [data-view]")) {
      other.classList.toggle("active", other === button);
    }
    map?.set3d(button.dataset.view === "3d");
  });
}
// Area of the scenario to take obstacles from: its objects and coverage grid,
// plus a margin, as East-North limits in metres.
const AREA_MARGIN_M = 50;
const TERRAIN_SPACING_M = 15;
const MAX_AREA_SIDE_M = 4000;

function obstacleArea(used) {
  const points = GROUPS.flatMap((g) => used[g.key] ?? []).map((o) => o.state.position_enu_m)
    .map((p) => [p.x, p.y]);
  for (const t of used.scene?.trajectories ?? []) {
    for (const w of t.waypoints) points.push([w.position_enu_m.x, w.position_enu_m.y]);
  }
  const map = used.coverage;
  if (map) {
    points.push([map.west_m, map.south_m],
                [map.west_m + map.spacing_m * (map.columns - 1),
                 map.south_m + map.spacing_m * (map.rows - 1)]);
  }
  points.push([0, 0]);
  const east = points.map((p) => p[0]);
  const north = points.map((p) => p[1]);
  const box = [Math.min(...east) - AREA_MARGIN_M, Math.min(...north) - AREA_MARGIN_M,
               Math.max(...east) + AREA_MARGIN_M, Math.max(...north) + AREA_MARGIN_M];
  if (box[2] - box[0] > MAX_AREA_SIDE_M || box[3] - box[1] > MAX_AREA_SIDE_M) {
    throw new Error(`the scenario spreads over more than ${MAX_AREA_SIDE_M / 1000} km`);
  }
  return box;
}

async function addObstacles(used, geojson, terrain) {
  const result = await api("/api/buildings", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ scenario: used, geojson, terrain }),
  });
  load(JSON.stringify(result.scenario));
  return result;
}

$("map-obstacles").addEventListener("click", async () => {
  const button = $("map-obstacles");
  button.disabled = true;
  setStatus("Reading the buildings and relief of the map\u2026");
  try {
    const used = JSON.parse($("json").value);
    const [west, south, east, north] = obstacleArea(used);
    const lonLat = (e, n) => StudioMap.toLonLat(e, n, used.origin);
    const found = await MapObstacles.buildings([...lonLat(west, south), ...lonLat(east, north)]);
    if (!found.collection.features.length) throw new Error("the map has no building here");
    // A grid one post wider than the area, over every building corner too.
    const corners = found.collection.features.flatMap((f) => f.geometry.coordinates[0])
      .map(([lon, lat]) => StudioMap.toLocal(lon, lat, used.origin));
    const low = (i, v) => corners.reduce((a, c) => Math.min(a, c[i]), v) - TERRAIN_SPACING_M;
    const high = (i, v) => corners.reduce((a, c) => Math.max(a, c[i]), v) + TERRAIN_SPACING_M;
    const grid = { west_m: low(0, west), south_m: low(1, south), spacing_m: TERRAIN_SPACING_M };
    grid.columns = Math.ceil((high(0, east) - grid.west_m) / TERRAIN_SPACING_M) + 1;
    grid.rows = Math.ceil((high(1, north) - grid.south_m) / TERRAIN_SPACING_M) + 1;
    const posts = [];
    for (let row = 0; row < grid.rows; row++) {
      for (let column = 0; column < grid.columns; column++) {
        posts.push(lonLat(grid.west_m + column * TERRAIN_SPACING_M,
                          grid.south_m + row * TERRAIN_SPACING_M));
      }
    }
    grid.elevations_m = (await MapObstacles.heights(posts)).map((h) => Math.round(h * 10) / 10);
    const result = await addObstacles(used, JSON.stringify(found.collection), grid);
    setStatus(`${result.buildings} buildings and the relief of the map added. ` +
      `${found.defaults} buildings have the 5 m default (height unknown); others come from ` +
      "OpenStreetMap height or storey count" +
      (result.counted ? "" : ". The propagation model of this scenario ignores them"));
  } catch (error) {
    setStatus(`Map obstacles: ${error.message}`, true);
  } finally {
    button.disabled = false;
  }
});
$("buildings").addEventListener("change", async (event) => {
  const file = event.target.files[0];
  if (!file) return;
  try {
    const result = await addObstacles(JSON.parse($("json").value), await file.text());
    setStatus(`${result.buildings} buildings from ${file.name} added to the scenario` +
      (result.default_heights ? `, ${result.default_heights} with a 6 m default height` : "") +
      (result.counted ? "" : ". Its propagation model ignores them"));
  } catch (error) {
    setStatus(`${file.name}: ${error.message}`, true);
  }
  event.target.value = "";
});
window.addEventListener("resize", () => map?.resize());
startMap();

(async () => {
  try {
    const { examples } = await api("/api/examples");
    for (const name of examples) $("examples").append(element("option", name));
    const first = examples.includes("cuas_drone_isac") ? "cuas_drone_isac" : examples[0];
    $("examples").value = first;
    await loadExample(first);
  } catch (error) {
    setStatus(error.message, true);
  }
})();
