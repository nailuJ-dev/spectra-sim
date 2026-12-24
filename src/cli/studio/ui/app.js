"use strict";
// All values shown here are inserted with textContent or as image data, never
// as HTML, so scenario text cannot inject markup.

const $ = (id) => document.getElementById(id);
const canvas = $("map");
let scenario = null;
let selected = null; // {group, index}
let view = null; // world-to-screen transform
let dragging = false;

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

function niceStep(span) {
  const raw = span / 6;
  const power = 10 ** Math.floor(Math.log10(raw));
  return [1, 2, 5, 10].map((m) => m * power).find((s) => s >= raw);
}

function computeView(width, height) {
  const points = objects().map((o) => o.item.state.position_enu_m);
  const xs = points.map((p) => p.x).concat(0);
  const ys = points.map((p) => p.y).concat(0);
  const cx = (Math.min(...xs) + Math.max(...xs)) / 2;
  const cy = (Math.min(...ys) + Math.max(...ys)) / 2;
  const spanX = Math.max(Math.max(...xs) - Math.min(...xs), 100) * 1.3;
  const spanY = Math.max(Math.max(...ys) - Math.min(...ys), 100) * 1.3;
  const scale = Math.min(width / spanX, height / spanY);
  return { cx, cy, scale, width, height };
}

const toScreen = (x, y) => [view.width / 2 + (x - view.cx) * view.scale,
                            view.height / 2 - (y - view.cy) * view.scale];
const toWorld = (sx, sy) => [view.cx + (sx - view.width / 2) / view.scale,
                             view.cy - (sy - view.height / 2) / view.scale];

function draw() {
  const ratio = window.devicePixelRatio || 1;
  const width = canvas.clientWidth;
  const height = canvas.clientHeight;
  canvas.width = width * ratio;
  canvas.height = height * ratio;
  const ctx = canvas.getContext("2d");
  ctx.scale(ratio, ratio);
  // Keep the frame still while dragging so the object follows the pointer.
  if (!dragging || !view) view = computeView(width, height);
  const style = getComputedStyle(document.body);
  ctx.font = "12px system-ui, sans-serif";
  ctx.strokeStyle = style.getPropertyValue("--line");
  ctx.fillStyle = style.getPropertyValue("--muted");
  const step = niceStep(width / view.scale);
  const [left, top] = toWorld(0, 0);
  const [right, bottom] = toWorld(width, height);
  for (let x = Math.ceil(left / step) * step; x <= right; x += step) {
    const [sx] = toScreen(x, 0);
    ctx.beginPath(); ctx.moveTo(sx, 0); ctx.lineTo(sx, height); ctx.stroke();
    ctx.fillText(`${Math.round(x)} m`, sx + 3, height - 6);
  }
  for (let y = Math.ceil(bottom / step) * step; y <= top; y += step) {
    const [, sy] = toScreen(0, y);
    ctx.beginPath(); ctx.moveTo(0, sy); ctx.lineTo(width, sy); ctx.stroke();
    ctx.fillText(`${Math.round(y)} m`, 4, sy - 3);
  }
  for (const { group, index, item } of objects()) {
    const [sx, sy] = toScreen(item.state.position_enu_m.x, item.state.position_enu_m.y);
    const v = item.state.velocity_enu_mps;
    ctx.strokeStyle = group.color;
    ctx.fillStyle = group.color;
    ctx.lineWidth = 2;
    if (v && (v.x || v.y)) {
      const length = Math.hypot(v.x, v.y);
      ctx.beginPath(); ctx.moveTo(sx, sy);
      ctx.lineTo(sx + 28 * v.x / length, sy - 28 * v.y / length); ctx.stroke();
    }
    ctx.beginPath(); ctx.arc(sx, sy, 7, 0, 2 * Math.PI); ctx.fill();
    if (selected && selected.group === group.key && selected.index === index) {
      ctx.beginPath(); ctx.arc(sx, sy, 12, 0, 2 * Math.PI); ctx.stroke();
    }
    ctx.lineWidth = 1;
    ctx.fillStyle = style.getPropertyValue("--text");
    const caption = `${group.label}: ${item.id}`;
    const captionWidth = ctx.measureText(caption).width;
    // Put the caption on the left when it would leave the canvas.
    ctx.fillText(caption, sx + 14 + captionWidth > width ? sx - 14 - captionWidth : sx + 14, sy + 4);
  }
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
  selected = null;
  view = null;
  writeJson();
  draw();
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

function showResults(result) {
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
    const result = await api("/api/run", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: $("json").value,
    });
    showResults(result);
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

function pointer(event) {
  const box = canvas.getBoundingClientRect();
  return [event.clientX - box.left, event.clientY - box.top];
}

canvas.addEventListener("pointerdown", (event) => {
  const [px, py] = pointer(event);
  const hit = objects().find(({ item }) => {
    const [sx, sy] = toScreen(item.state.position_enu_m.x, item.state.position_enu_m.y);
    return Math.hypot(px - sx, py - sy) <= 12;
  });
  selected = hit ? { group: hit.group.key, index: hit.index } : null;
  dragging = Boolean(hit);
  if (hit) canvas.setPointerCapture(event.pointerId);
  draw();
  inspect();
});
canvas.addEventListener("pointermove", (event) => {
  if (!dragging || !selected) return;
  const [x, y] = toWorld(...pointer(event));
  const position = scenario[selected.group][selected.index].state.position_enu_m;
  position.x = Math.round(x * 10) / 10;
  position.y = Math.round(y * 10) / 10;
  draw();
});
for (const type of ["pointerup", "pointercancel"]) {
  canvas.addEventListener(type, () => {
    if (!dragging) return;
    dragging = false;
    writeJson();
    draw();
    inspect();
  });
}

$("json").addEventListener("change", () => {
  try {
    scenario = JSON.parse($("json").value);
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
window.addEventListener("resize", draw);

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
