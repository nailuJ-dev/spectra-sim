"use strict";
// Scenario map on MapLibre GL JS. Scenario positions are metres east, north
// and up from the scenario origin. The online background (streets, buildings
// and relief) is for orientation: it does not change the simulated results.

const StudioMap = (() => {
  const WGS84_A = 6378137.0;
  const WGS84_E2 = 6.69437999014e-3;
  const STYLE_URL = "https://tiles.openfreemap.org/styles/liberty";
  const DEM_TILES = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png";
  const DEM_CREDIT = '<a href="https://github.com/tilezen/joerd/blob/master/docs/attribution.md" ' +
                     'target="_blank" rel="noopener">Terrain Tiles</a>';
  const VELOCITY_SECONDS = 10; // length of the velocity line
  const TILT = { pitch: 55, bearing: -20 };
  const TILT_ZOOM = 0.9; // zoom out by this much to keep objects in a tilted view
  const EMPTY = { type: "FeatureCollection", features: [] };

  // Metres per radian of latitude and longitude at the origin (WGS-84
  // tangent plane), adequate for display over a few tens of kilometres.
  function radii(origin) {
    const lat0 = origin.latitude_deg * Math.PI / 180;
    const s = Math.sin(lat0);
    const w = Math.sqrt(1 - WGS84_E2 * s * s);
    return {
      east: WGS84_A / w * Math.cos(lat0),
      north: WGS84_A * (1 - WGS84_E2) / (w * w * w),
    };
  }
  const toLonLat = (east, north, origin) => [
    origin.longitude_deg + east / radii(origin).east * 180 / Math.PI,
    origin.latitude_deg + north / radii(origin).north * 180 / Math.PI,
  ];
  const toLocal = (lon, lat, origin) => [
    (lon - origin.longitude_deg) * Math.PI / 180 * radii(origin).east,
    (lat - origin.latitude_deg) * Math.PI / 180 * radii(origin).north,
  ];

  const line = (coordinates, color) =>
    ({ type: "Feature", properties: { color }, geometry: { type: "LineString", coordinates } });

  // Buildings of a user GeoJSON file, with a height in metres taken from
  // `height`, else `building:levels` x 3 m, else 6 m.
  function parseBuildings(text) {
    const data = JSON.parse(text);
    const features = (data.type === "FeatureCollection" ? data.features : [data])
      .filter((f) => ["Polygon", "MultiPolygon"].includes(f.geometry?.type))
      .map((f) => ({
        type: "Feature",
        geometry: f.geometry,
        properties: {
          height: parseFloat(f.properties?.height) ||
                  parseFloat(f.properties?.["building:levels"]) * 3 || 6,
        },
      }));
    if (!features.length) throw new Error("no polygon found in the GeoJSON file");
    return { type: "FeatureCollection", features };
  }

  // `events` receives onSelect(key) and onMove(key, east, north).
  function create(container, events) {
    maplibregl.setWorkerUrl("maplibre-gl-csp-worker.js");
    let map = null;
    let ready = false;
    let online = true;
    let is3d = false;
    let markers = [];
    let scene = { origin: null, objects: [] };
    let buildings = EMPTY;
    let coverage = null;

    const blankStyle = () => ({
      version: 8,
      sources: {},
      layers: [{ id: "background", type: "background", paint: {
        "background-color": getComputedStyle(document.body).getPropertyValue("--panel").trim() } }],
    });

    // A grid around the origin, drawn when the online background is off.
    function grid() {
      if (online || !scene.origin) return EMPTY;
      const points = scene.objects.map((o) => o.position);
      const span = Math.max(100, ...points.map((p) => Math.max(Math.abs(p[0]), Math.abs(p[1]))));
      const power = 10 ** Math.floor(Math.log10(span / 3));
      const step = [1, 2, 5, 10].map((m) => m * power).find((s) => s >= span / 3);
      const half = step * 8;
      const features = [];
      for (let d = -half; d <= half; d += step) {
        const color = d === 0 ? "#6b7785" : "#aab2bd";
        features.push(line([toLonLat(d, -half, scene.origin), toLonLat(d, half, scene.origin)], color));
        features.push(line([toLonLat(-half, d, scene.origin), toLonLat(half, d, scene.origin)], color));
      }
      return { type: "FeatureCollection", features };
    }

    function velocities() {
      return { type: "FeatureCollection", features: scene.objects
        .filter((o) => o.velocity && (o.velocity[0] || o.velocity[1]))
        .map((o) => line([
          toLonLat(o.position[0], o.position[1], scene.origin),
          toLonLat(o.position[0] + o.velocity[0] * VELOCITY_SECONDS,
                   o.position[1] + o.velocity[1] * VELOCITY_SECONDS, scene.origin),
        ], o.color)) };
    }

    // Coverage is drawn on the map itself: one height as a flat layer, and in
    // the 3D view every height as a volume of the cells above a threshold.
    function addCoverageLayers() {
      const labels = map.getStyle().layers.find((l) => l.type === "symbol")?.id;
      if (!map.getSource("scenario-buildings")) {
        map.addSource("scenario-buildings", { type: "geojson", data: EMPTY });
        map.addLayer({
          id: "scenario-buildings", source: "scenario-buildings", type: "fill-extrusion",
          paint: { "fill-extrusion-color": "#5f5348", "fill-extrusion-opacity": 0.9,
                   "fill-extrusion-height": ["get", "height"] },
        });
      }
      if (!map.getSource("coverage-volume")) {
        map.addSource("coverage-volume", { type: "geojson", data: EMPTY });
        map.addLayer({
          id: "coverage-volume", source: "coverage-volume", type: "fill-extrusion",
          paint: { "fill-extrusion-color": ["get", "color"], "fill-extrusion-opacity": 0.45,
                   "fill-extrusion-base": ["get", "base"], "fill-extrusion-height": ["get", "top"] },
        }, labels);
      }
    }

    // Corner of the grid cells: `column` and `row` count cell edges.
    function corner(grid, column, row) {
      return toLonLat(grid.west + (column - 0.5) * grid.spacing,
                      grid.south + (row - 0.5) * grid.spacing, scene.origin);
    }

    function coverageImage(data) {
      const { columns, rows } = data.grid;
      const canvas = document.createElement("canvas");
      canvas.width = columns;
      canvas.height = rows;
      const context = canvas.getContext("2d");
      data.values[data.layer].forEach((value, index) => {
        if (value === null) return;
        context.fillStyle = data.color(value);
        context.fillRect(index % columns, rows - 1 - Math.floor(index / columns), 1, 1);
      });
      return canvas;
    }

    function volume(data) {
      const { columns } = data.grid;
      const h = data.heights;
      // Each height stands for the slab reaching halfway to its neighbours.
      const edges = [0, ...h.slice(1).map((v, i) => (v + h[i]) / 2)];
      edges.push(h.length > 1 ? 2 * h[h.length - 1] - edges[edges.length - 1] : 2 * h[0]);
      const features = [];
      data.values.forEach((layer, level) => {
        layer.forEach((value, index) => {
          if (value === null || value < data.threshold) return;
          const column = index % columns;
          const row = Math.floor(index / columns);
          features.push({
            type: "Feature",
            properties: { color: data.color(value), base: edges[level], top: edges[level + 1] },
            geometry: { type: "Polygon", coordinates: [[
              corner(data.grid, column, row), corner(data.grid, column + 1, row),
              corner(data.grid, column + 1, row + 1), corner(data.grid, column, row + 1),
              corner(data.grid, column, row),
            ]] },
          });
        });
      });
      return { type: "FeatureCollection", features };
    }

    function drawCoverage() {
      if (!ready || !scene.origin) return;
      const data = coverage;
      map.getSource("scenario-buildings").setData({ type: "FeatureCollection",
        features: (data?.buildings ?? []).map((b) => {
          const ring = b.footprint_enu_m.map((p) => toLonLat(p[0], p[1], scene.origin));
          return { type: "Feature", properties: { height: is3d ? b.height_m : 0 },
                   geometry: { type: "Polygon", coordinates: [[...ring, ring[0]]] } };
        }) });
      map.getSource("coverage-volume").setData(data && is3d ? volume(data) : EMPTY);
      if (map.getLayer("coverage")) map.removeLayer("coverage");
      if (map.getSource("coverage")) map.removeSource("coverage");
      if (!data) return;
      const { columns, rows } = data.grid;
      map.addSource("coverage", { type: "canvas", canvas: coverageImage(data), animate: false, coordinates: [
        corner(data.grid, 0, rows), corner(data.grid, columns, rows),
        corner(data.grid, columns, 0), corner(data.grid, 0, 0),
      ] });
      map.addLayer({ id: "coverage", source: "coverage", type: "raster",
                     paint: { "raster-opacity": is3d ? 0.4 : 0.65, "raster-resampling": "nearest",
                              "raster-fade-duration": 0 } }, "coverage-volume");
    }

    function addLayers() {
      for (const id of ["grid", "velocity", "user-buildings"]) {
        if (!map.getSource(id)) map.addSource(id, { type: "geojson", data: EMPTY });
      }
      const lineLayer = (id, width) => map.getLayer(id) || map.addLayer({
        id, source: id, type: "line",
        paint: { "line-color": ["get", "color"], "line-width": width },
      });
      lineLayer("grid", 1);
      map.getLayer("user-buildings") || map.addLayer({
        id: "user-buildings", source: "user-buildings", type: "fill-extrusion",
        paint: { "fill-extrusion-color": "#8d7b68", "fill-extrusion-opacity": 0.85,
                 "fill-extrusion-height": ["get", "height"] },
      });
      addCoverageLayers();
      lineLayer("velocity", 3);
      if (online && !map.getSource("dem")) {
        map.addSource("dem", { type: "raster-dem", tiles: [DEM_TILES], tileSize: 256,
                               maxzoom: 15, encoding: "terrarium", attribution: DEM_CREDIT });
      }
      ready = true;
      applyDimension();
      refresh();
      drawCoverage();
    }

    function refresh() {
      if (!ready || !scene.origin) return;
      map.getSource("grid").setData(grid());
      map.getSource("velocity").setData(velocities());
      map.getSource("user-buildings").setData(buildings);
    }

    function applyDimension() {
      if (!ready) return;
      map.setTerrain(is3d && online ? { source: "dem", exaggeration: 1 } : null);
      // The street style extrudes its own buildings; flatten them in plan view.
      if (map.getLayer("building-3d")) {
        map.setLayoutProperty("building-3d", "visibility", is3d ? "visible" : "none");
      }
      if (map.getLayer("user-buildings")) {
        map.setPaintProperty("user-buildings", "fill-extrusion-height",
                             is3d ? ["get", "height"] : 0);
      }
    }

    function setMarkers() {
      for (const marker of markers) marker.remove();
      markers = scene.objects.map((object) => {
        const node = document.createElement("div");
        node.className = object.selected ? "marker selected" : "marker";
        const dot = document.createElement("span");
        dot.className = "dot";
        dot.style.background = object.color;
        const caption = document.createElement("span");
        caption.className = "caption";
        caption.textContent = `${object.label} (up ${Math.round(object.position[2])} m)`;
        node.append(dot, caption);
        const marker = new maplibregl.Marker({ element: node, anchor: "left", offset: [-8, 0],
                                               draggable: true, opacityWhenCovered: "1" })
          .setLngLat(toLonLat(object.position[0], object.position[1], scene.origin))
          .addTo(map);
        node.addEventListener("click", (event) => {
          event.stopPropagation();
          events.onSelect(object.key);
        });
        marker.on("dragend", () => {
          const { lng, lat } = marker.getLngLat();
          events.onMove(object.key, ...toLocal(lng, lat, scene.origin));
        });
        return marker;
      });
    }

    function fit() {
      if (!map || !scene.origin) return;
      const points = scene.objects.map((o) => toLonLat(o.position[0], o.position[1], scene.origin));
      if (coverage) {
        points.push(corner(coverage.grid, 0, 0),
                    corner(coverage.grid, coverage.grid.columns, coverage.grid.rows));
      }
      if (!points.length) points.push(toLonLat(0, 0, scene.origin));
      const bounds = points.reduce((b, p) => b.extend(p),
                                   new maplibregl.LngLatBounds(points[0], points[0]));
      map.fitBounds(bounds, { padding: { top: 60, bottom: 60, left: 50, right: 170 },
                              maxZoom: 17, pitch: 0, bearing: 0, duration: 0 });
      // A coverage grid is already the whole area of interest: keep it large.
      if (is3d) map.jumpTo({ ...TILT, zoom: map.getZoom() - (coverage ? 0 : TILT_ZOOM) });
    }

    function start() {
      map?.remove();
      ready = false;
      markers = [];
      map = new maplibregl.Map({
        container,
        style: online ? STYLE_URL : blankStyle(),
        center: scene.origin ? [scene.origin.longitude_deg, scene.origin.latitude_deg] : [0, 0],
        zoom: 14,
        maxPitch: 75,
      });
      map.addControl(new maplibregl.NavigationControl({ visualizePitch: true }), "top-right");
      map.addControl(new maplibregl.ScaleControl({ unit: "metric" }), "bottom-left");
      map.on("style.load", addLayers);
      map.on("click", () => events.onSelect(null));
      if (scene.origin) {
        setMarkers();
        fit();
      }
    }

    return {
      // `refit` recentres the view, for a newly loaded scenario.
      show(next, refit) {
        scene = next;
        if (!scene.origin) return;
        if (!map) { start(); return; }
        setMarkers();
        refresh();
        if (refit) fit();
      },
      setOnline(value) {
        online = value;
        if (map) start();
      },
      set3d(value) {
        is3d = value;
        if (!map) return;
        applyDimension();
        drawCoverage();
        fit();
      },
      setBuildings(collection) {
        buildings = collection ?? EMPTY;
        refresh();
      },
      // `refit` also brings the whole grid into view.
      setCoverage(data, refit) {
        coverage = data;
        if (!map) return;
        drawCoverage();
        if (refit) fit();
      },
      resize() { map?.resize(); },
    };
  }

  return { create, parseBuildings, toLonLat, toLocal };
})();
