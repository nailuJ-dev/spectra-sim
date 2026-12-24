"use strict";
// Buildings and relief of the map background, read on request from the same
// tiles the map displays, to be added to the scenario.

const MapObstacles = (() => {
  const TILEJSON_URL = "https://tiles.openfreemap.org/planet";
  const DEM_URL = "https://s3.amazonaws.com/elevation-tiles-prod/terrarium";
  const ZOOM = 14; // Largest zoom of the vector tiles; used for the relief too.
  const MAX_TILES = 16;
  // Height the tile schema (OpenMapTiles) gives a building without any.
  const DEFAULT_HEIGHT_M = 5;

  // Web Mercator tile coordinates, with fractions.
  const tileX = (lon) => (lon + 180) / 360 * 2 ** ZOOM;
  const tileY = (lat) => {
    const phi = lat * Math.PI / 180;
    return (1 - Math.asinh(Math.tan(phi)) / Math.PI) / 2 * 2 ** ZOOM;
  };
  const lonAt = (x) => x / 2 ** ZOOM * 360 - 180;
  const latAt = (y) => Math.atan(Math.sinh(Math.PI * (1 - 2 * y / 2 ** ZOOM))) * 180 / Math.PI;

  // Tiles covering `bounds` = [west, south, east, north] in degrees.
  function tilesOf([west, south, east, north]) {
    const tiles = [];
    for (let x = Math.floor(tileX(west)); x <= Math.floor(tileX(east)); x++) {
      for (let y = Math.floor(tileY(north)); y <= Math.floor(tileY(south)); y++) {
        tiles.push([x, y]);
      }
    }
    if (tiles.length > MAX_TILES) throw new Error("the area is too large: keep it within a few kilometres");
    return tiles;
  }

  // Protocol buffers reader, enough for Mapbox Vector Tiles.
  function fields(bytes) {
    let at = 0;
    const varint = () => {
      let value = 0;
      let factor = 1;
      for (;;) {
        const byte = bytes[at++];
        value += (byte & 0x7f) * factor;
        if (byte < 0x80) return value;
        factor *= 128;
      }
    };
    const out = [];
    while (at < bytes.length) {
      const key = varint();
      const wire = key % 8;
      let value;
      if (wire === 0) value = varint();
      else if (wire === 2) {
        const length = varint();
        value = bytes.subarray(at, at += length);
      } else {
        const length = wire === 5 ? 4 : 8;
        value = bytes.subarray(at, at += length);
      }
      out.push([Math.floor(key / 8), value, wire]);
    }
    return out;
  }

  function packed(bytes) {
    const out = [];
    let value = 0;
    let factor = 1;
    for (const byte of bytes) {
      value += (byte & 0x7f) * factor;
      factor *= 128;
      if (byte < 0x80) {
        out.push(value);
        value = 0;
        factor = 1;
      }
    }
    return out;
  }

  // A tag value: string, float, double, integer or boolean.
  function tagValue(bytes) {
    const [field, value] = fields(bytes)[0];
    const view = () => new DataView(value.buffer, value.byteOffset, value.byteLength);
    if (field === 1) return new TextDecoder().decode(value);
    if (field === 2) return view().getFloat32(0, true);
    if (field === 3) return view().getFloat64(0, true);
    if (field === 6) return value % 2 ? -(value + 1) / 2 : value / 2;
    return field === 7 ? Boolean(value) : value;
  }

  // Rings of a polygon geometry, in tile units.
  function rings(commands) {
    const out = [];
    const zigzag = (n) => (n % 2 ? -(n + 1) / 2 : n / 2);
    let x = 0;
    let y = 0;
    for (let i = 0; i < commands.length;) {
      const command = commands[i] % 8;
      const count = Math.floor(commands[i++] / 8);
      if (command === 7) continue; // ClosePath carries no point.
      for (let k = 0; k < count; k++) {
        x += zigzag(commands[i++]);
        y += zigzag(commands[i++]);
        if (command === 1) out.push([]);
        out[out.length - 1].push([x, y]);
      }
    }
    return out;
  }

  // Shoelace area; positive for the outer rings of a vector tile.
  const area = (ring) => ring.reduce((sum, [x, y], i) => {
    const [u, v] = ring[(i + 1) % ring.length];
    return sum + x * v - u * y;
  }, 0) / 2;

  // Cuts a ring to the square [0, size], so that the buffers of neighbouring
  // tiles do not count a building twice.
  function clip(ring, size) {
    let out = ring;
    for (const [axis, limit, keep] of [[0, 0, 1], [0, size, -1], [1, 0, 1], [1, size, -1]]) {
      const input = out;
      out = [];
      input.forEach((point, i) => {
        const previous = input[(i + input.length - 1) % input.length];
        const inside = (point[axis] - limit) * keep >= 0;
        if (inside !== (previous[axis] - limit) * keep >= 0) {
          const t = (limit - previous[axis]) / (point[axis] - previous[axis]);
          out.push([previous[0] + t * (point[0] - previous[0]),
                    previous[1] + t * (point[1] - previous[1])]);
        }
        if (inside) out.push(point);
      });
    }
    return out;
  }

  // Building footprints of one vector tile as GeoJSON features.
  function buildingsOfTile(bytes, x, y) {
    const features = [];
    for (const [field, layer] of fields(bytes)) {
      if (field !== 3) continue;
      const parts = fields(layer);
      const text = (part) => new TextDecoder().decode(part);
      if (!parts.some(([f, v]) => f === 1 && text(v) === "building")) continue;
      const keys = parts.filter(([f]) => f === 3).map(([, v]) => text(v));
      const values = parts.filter(([f]) => f === 4).map(([, v]) => tagValue(v));
      const extent = parts.find(([f]) => f === 5)?.[1] ?? 4096;
      for (const [, feature] of parts.filter(([f]) => f === 2)) {
        const own = Object.fromEntries(fields(feature).map(([f, v]) => [f, v]));
        if (own[3] !== 3 || !own[4]) continue; // Polygons only.
        const tags = packed(own[2] ?? []);
        const properties = {};
        for (let i = 0; i < tags.length; i += 2) properties[keys[tags[i]]] = values[tags[i + 1]];
        // An outline replaced by its building parts is flagged `hide_3d`.
        if (properties.hide_3d) continue;
        for (const ring of rings(packed(own[4]))) {
          if (area(ring) <= 0) continue; // Courtyards are ignored.
          const cut = clip(ring, extent);
          if (cut.length < 3 || area(cut) <= 0) continue;
          const corners = cut.map(([u, v]) => [lonAt(x + u / extent), latAt(y + v / extent)]);
          features.push({
            type: "Feature",
            properties: { height: properties.render_height ?? DEFAULT_HEIGHT_M },
            geometry: { type: "Polygon", coordinates: [[...corners, corners[0]]] },
          });
        }
      }
    }
    return features;
  }

  async function download(url) {
    const response = await fetch(url);
    if (!response.ok) throw new Error(`${new URL(url).host}: ${response.status}`);
    return response;
  }

  // Buildings touching `bounds`, and how many only have the default height.
  async function buildings(bounds) {
    const [template] = (await (await download(TILEJSON_URL)).json()).tiles;
    const [west, south, east, north] = bounds;
    const features = [];
    for (const [x, y] of tilesOf(bounds)) {
      const url = template.replace("{z}", ZOOM).replace("{x}", x).replace("{y}", y);
      const bytes = new Uint8Array(await (await download(url)).arrayBuffer());
      features.push(...buildingsOfTile(bytes, x, y).filter((f) => {
        const ring = f.geometry.coordinates[0];
        return ring.some(([lon]) => lon >= west) && ring.some(([lon]) => lon <= east) &&
               ring.some(([, lat]) => lat >= south) && ring.some(([, lat]) => lat <= north);
      }));
    }
    return {
      collection: { type: "FeatureCollection", features },
      defaults: features.filter((f) => f.properties.height === DEFAULT_HEIGHT_M).length,
    };
  }

  // Ground height in metres at each [lon, lat] of `points`, from the terrain
  // tiles, interpolated between pixel centres.
  async function heights(points) {
    const lons = points.map((p) => p[0]);
    const lats = points.map((p) => p[1]);
    // Half a pixel more, for the interpolation at the edges.
    const pad = 360 / 2 ** ZOOM / 256;
    const bounds = [Math.min(...lons) - pad, Math.min(...lats) - pad,
                    Math.max(...lons) + pad, Math.max(...lats) + pad];
    const pixels = new Map();
    for (const [x, y] of tilesOf(bounds)) {
      const blob = await (await download(`${DEM_URL}/${ZOOM}/${x}/${y}.png`)).blob();
      const image = await createImageBitmap(blob, { colorSpaceConversion: "none",
                                                    premultiplyAlpha: "none" });
      const canvas = new OffscreenCanvas(256, 256);
      const context = canvas.getContext("2d", { willReadFrequently: true });
      context.drawImage(image, 0, 0);
      pixels.set(`${x}/${y}`, context.getImageData(0, 0, 256, 256).data);
    }
    const at = (column, row) => {
      const data = pixels.get(`${Math.floor(column / 256)}/${Math.floor(row / 256)}`);
      const i = 4 * ((row % 256) * 256 + (column % 256));
      // Terrarium encoding, in metres.
      return data[i] * 256 + data[i + 1] + data[i + 2] / 256 - 32768;
    };
    return points.map(([lon, lat]) => {
      const x = tileX(lon) * 256 - 0.5;
      const y = tileY(lat) * 256 - 0.5;
      const [i, j] = [Math.floor(x), Math.floor(y)];
      const [fx, fy] = [x - i, y - j];
      const top = at(i, j) * (1 - fx) + at(i + 1, j) * fx;
      const bottom = at(i, j + 1) * (1 - fx) + at(i + 1, j + 1) * fx;
      return top * (1 - fy) + bottom * fy;
    });
  }

  return { buildings, heights, buildingsOfTile };
})();
