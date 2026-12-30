// The pieces of a torrent as drops of one liquid. A missing piece is a dot. As it comes in
// it swells into a drop, and drops that touch run together, so a finished torrent is one body.
// First byte at the top left, last at the bottom right.

const SIDE = 17; // css pixels per drop
const SPILL = 4; // css pixels a drop of the last row hangs below it
const CHANNELS = 4; // laid, coming, gone, lit
const SCALE = 200; // a byte holds 0 to 1.27, which leaves room for the springs to overshoot
const NO_DOT = 1.2; // in the third channel, where not even an empty place should show
const STIFFNESS = 210, DAMPING = 21;
const stillness = matchMedia("(prefers-reduced-motion: reduce)");

const VERTEX = `#version 300 es
void main() { gl_Position = vec4(vec2((gl_VertexID << 1) & 2, gl_VertexID & 2) * 2.0 - 1.0, 0, 1); }`;

const FRAGMENT = `#version 300 es
precision highp float;
uniform sampler2D cells;
uniform ivec2 grid;
uniform vec2 cell, start;
uniform float height;
uniform vec4 high, low, glint, coming, bare;
out vec4 color;

const float REACH = 0.62, BLEND = 0.15;

vec4 at(ivec2 c) {
  // The liquid runs off the window on every side but the lower one.
  c = ivec2(c.x < 0 ? -1 - c.x : min(c.x, grid.x - 1), max(c.y, 0));
  if (c.y >= grid.y) return vec4(0, 0, 0, 1);
  return texelFetch(cells, c, 0) * ${(255 / SCALE).toFixed(4)};
}

void over(vec3 paint, float cover) { color = color * (1.0 - cover) + vec4(paint, 1) * cover; }

void main() {
  vec2 px = vec2(gl_FragCoord.x, height - gl_FragCoord.y) - start;
  // Beneath the list the drops go on as a mirror image, for the glass to bend.
  px.x = abs(px.x);
  vec2 p = px / cell;
  ivec2 c = ivec2(floor(p));
  vec2 f = fract(p) - 0.5;
  float hair = 1.0 / min(cell.x, cell.y);

  float laid = 0.0, wet = 0.0;
  vec2 slope = vec2(0);
  for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++) {
    vec4 near = at(c + ivec2(x, y));
    vec2 away = f - vec2(x, y);
    float far = length(away) + 1e-4;
    if (near.r > 0.01) {
      float pull = exp((REACH * near.r - far) / BLEND);
      laid += pull;
      slope += pull * away / far;
    }
    if (near.g > 0.01) wet += exp((0.40 * near.g - far) / 0.05);
  }
  float body = -BLEND * log(laid + 1e-9);
  float drop = -0.05 * log(wet + 1e-9);
  slope /= laid + 1e-9;

  vec4 own = at(c);
  float far = length(f);
  float empty = clamp(1.0 - own.r * 4.0, 0.0, 1.0) * clamp(1.0 - own.g * 2.0, 0.0, 1.0) * clamp((1.15 - own.b) * 8.0, 0.0, 1.0);
  float ring = clamp(0.5 - (abs(far - 0.17) - 0.028) / hair, 0.0, 1.0);
  float point = clamp(0.5 - (far - 0.085) / hair, 0.0, 1.0);

  color = vec4(0);
  over(bare.rgb, mix(point * bare.a, ring * min(1.0, bare.a * 1.9), min(own.b, 1.0)) * empty);
  over(coming.rgb, clamp(0.5 - drop / hair, 0.0, 1.0));

  vec3 honey = mix(high.rgb, low.rgb, clamp(p.y / float(grid.y), 0.0, 1.0));
  float rim = 1.0 - smoothstep(0.0, 0.2, -body);
  honey = mix(honey, low.rgb * 0.9, rim * smoothstep(-0.2, 1.0, dot(slope, vec2(0.45, 0.89))) * 0.75);
  honey = mix(honey, glint.rgb, rim * smoothstep(0.35, 1.0, dot(slope, vec2(-0.45, -0.89))) * glint.a);
  over(honey, clamp(0.5 - body / hair, 0.0, 1.0));

  color *= clamp(own.a, 0.0, 1.0);
}`;

export function bits(base64) {
  if (!base64) return new Uint8Array(0);
  return Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
}

const has = (field, i) => (field[i >> 3] >> (7 - (i & 7))) & 1;

/// The pieces one drop stands for. A small torrent spreads a piece over several drops.
export function piecesIn(cell, cells, pieces) {
  const from = Math.floor((cell * pieces) / cells);
  const to = Math.max(from + 1, Math.floor(((cell + 1) * pieces) / cells));
  return [from, Math.min(to, pieces)];
}

const painter = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
function rgba(css) {
  painter.clearRect(0, 0, 1, 1);
  painter.fillStyle = css;
  painter.fillRect(0, 0, 1, 1);
  return [...painter.getImageData(0, 0, 1, 1).data].map((byte) => byte / 255);
}

export class Liquid {
  constructor(canvas) {
    this.canvas = canvas;
    this.data = null;
    this.range = null;
    this.columns = this.rows = 0;
    this.prepare();
    canvas.addEventListener("webglcontextlost", (event) => event.preventDefault());
    canvas.addEventListener("webglcontextrestored", () => {
      this.prepare();
      this.fit();
    });
    new ResizeObserver(() => this.fit()).observe(canvas);
  }

  prepare() {
    const gl = (this.gl = this.canvas.getContext("webgl2", { antialias: false }));
    const program = gl.createProgram();
    for (const [type, source] of [[gl.VERTEX_SHADER, VERTEX], [gl.FRAGMENT_SHADER, FRAGMENT]]) {
      const shader = gl.createShader(type);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error("liquid: " + program && gl.getProgramInfoLog(program));
    gl.useProgram(program);
    this.at = (name) => gl.getUniformLocation(program, name);
    gl.bindVertexArray(gl.createVertexArray());
    gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
    for (const side of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, side, gl.NEAREST);
  }

  /// data is one of
  ///   { key, pieces, have, arriving, unavailable, depth }  a torrent, with bitfields already
  ///                                                 decoded, on the top part of the canvas
  ///   { key, side, shape(x, y) }                    a figure, x and y in drops from the middle,
  ///                                                 null where not even a dot belongs
  /// The same key keeps the drops where they are. A new one makes them flow into the new shape.
  set(data) {
    const flows = this.data?.key !== data.key;
    const refit = this.data?.side !== data.side;
    this.data = data;
    if (flows) this.range = null;
    if (refit || !this.columns) return this.fit();
    this.aim(flows);
  }

  /// Lights pieces [from, to) and fades the rest. null lights everything.
  highlight(range) {
    if (this.range?.[0] === range?.[0] && this.range?.[1] === range?.[1]) return;
    this.range = range;
    this.aim(false);
  }

  /// Drops near this point swell. null lets go.
  touch(clientX, clientY) {
    const box = this.canvas.getBoundingClientRect();
    this.finger = clientX == null ? null : [(clientX - box.left - this.inset) / this.side[0], (clientY - box.top) / this.side[1]];
    this.aim(false);
  }

  /// Pieces under a point given in client coordinates, or null.
  piecesAt(clientX, clientY) {
    if (!this.data?.pieces) return null;
    const box = this.canvas.getBoundingClientRect();
    const column = Math.floor((clientX - box.left - this.inset) / this.side[0]);
    const row = Math.floor((clientY - box.top) / this.side[1]);
    const rows = this.usedRows();
    if (column < 0 || row < 0 || column >= this.columns || row >= rows) return null;
    return piecesIn(row * this.columns + column, this.columns * rows, this.data.pieces);
  }

  usedRows() {
    return Math.min(this.rows, Math.max(2, Math.round(this.rows * (this.data?.depth ?? 1))));
  }

  fit() {
    const { clientWidth: width, clientHeight: height } = this.canvas;
    if (!width || !height) return;
    const style = getComputedStyle(this.canvas);
    const side = this.data?.side ?? SIDE;
    const scale = devicePixelRatio || 1;
    this.inset = parseFloat(style.getPropertyValue("--inset")) || 0;
    this.columns = Math.max(1, Math.round((width - this.inset) / side));
    this.rows = Math.max(1, Math.round((height - SPILL) / side));
    this.side = [(width - this.inset) / this.columns, (height - SPILL) / this.rows];
    const { gl, canvas, columns, rows } = this;
    canvas.width = Math.round(width * scale);
    canvas.height = Math.round(height * scale);
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.uniform2i(this.at("grid"), columns, rows);
    gl.uniform2f(this.at("cell"), this.side[0] * scale, this.side[1] * scale);
    gl.uniform2f(this.at("start"), this.inset * scale, 0);
    gl.uniform1f(this.at("height"), canvas.height);
    const cells = columns * rows;
    this.bytes = new Uint8Array(cells * CHANNELS);
    this.now = new Float32Array(cells * CHANNELS);
    this.pace = new Float32Array(cells * CHANNELS);
    this.goal = new Float32Array(cells * CHANNELS);
    this.wait = new Float32Array(cells);
    this.tint(style);
    this.plan();
    this.now.set(this.goal);
    this.draw();
  }

  /// Reads the colours again, after the theme has changed.
  tint(style = getComputedStyle(this.canvas)) {
    for (const name of ["high", "low", "glint", "coming", "bare"]) this.gl.uniform4fv(this.at(name), rgba(style.getPropertyValue("--drop-" + name)));
    if (this.columns) this.draw();
  }

  plan() {
    const { goal, columns, rows, data, range, finger } = this;
    const used = this.usedRows(), cells = columns * used;
    let whole = !!data?.pieces;
    for (let i = 0; i < goal.length; i++) goal[i] = [0, 0, NO_DOT, 1][i % CHANNELS];
    for (let cell = 0; cell < cells; cell++) {
      const i = cell * CHANNELS;
      goal[i + 2] = 0;
      if (data?.shape) {
        const column = cell % columns, row = Math.floor(cell / columns);
        let level = data.shape(column - (columns - 1) / 2, row - (rows - 1) / 2);
        if (level == null) goal[i + 2] = NO_DOT;
        if (finger) level = Math.max(level, 0.75 * Math.exp(-((column + 0.5 - finger[0]) ** 2 + (row + 0.5 - finger[1]) ** 2) / 3.5));
        goal[i] = level < 0.08 ? 0 : level;
      } else if (data?.pieces) {
        const [from, to] = piecesIn(cell, cells, data.pieces);
        let laid = 0, coming = 0, gone = 0;
        for (let piece = from; piece < to; piece++) {
          if (has(data.have, piece)) laid++;
          else if (has(data.arriving, piece)) coming++;
          else if (has(data.unavailable, piece)) gone++;
        }
        const share = laid / (to - from);
        whole &&= share === 1;
        if (coming) goal[i + 1] = 1;
        else if (laid) goal[i] = share === 1 ? 1 : 0.3 + share * 0.35;
        else if (gone) goal[i + 2] = 1;
        if (range && (to <= range[0] || from >= range[1])) goal[i + 3] = 0.2;
      }
    }
    // A whole body has nothing left to tell piece by piece, so its lower edge just runs.
    if (whole && used < rows) {
      for (let column = 0; column < columns; column++) {
        const run = 1.1 + Math.sin(column * 0.55 + data.pieces) * 0.8 + Math.sin(column * 1.7) * 0.75;
        for (let row = 0; row < Math.min(2, rows - used); row++) {
          const left = run - row;
          if (left > 0.25) goal[((used + row) * columns + column) * CHANNELS] = Math.min(1, left);
        }
      }
    }
  }

  aim(flows) {
    if (!this.columns) return;
    this.plan();
    if (stillness.matches) {
      this.now.set(this.goal);
      return this.draw();
    }
    // A new shape runs in from the left, a little unevenly.
    for (let cell = 0; cell < this.wait.length; cell++) {
      this.wait[cell] = flows ? ((cell % this.columns) / this.columns) * 0.22 + ((cell * 7919) % 13) * 0.006 : 0;
    }
    if (!this.frame) {
      this.last = performance.now();
      this.frame = requestAnimationFrame((time) => this.step(time));
    }
  }

  step(time) {
    const { now, pace, goal, wait } = this;
    const span = Math.min((time - this.last) / 1000, 1 / 30);
    this.last = time;
    let restless = false;
    for (let i = 0; i < now.length; i++) {
      const cell = i >> 2;
      if (wait[cell] > 0) {
        if (i % CHANNELS === CHANNELS - 1) wait[cell] -= span;
        restless = true;
        continue;
      }
      const gap = goal[i] - now[i];
      if (Math.abs(gap) < 0.003 && Math.abs(pace[i]) < 0.03) {
        now[i] = goal[i];
        pace[i] = 0;
        continue;
      }
      pace[i] += (gap * STIFFNESS - pace[i] * DAMPING) * span;
      now[i] += pace[i] * span;
      restless = true;
    }
    this.draw();
    this.frame = restless ? requestAnimationFrame((next) => this.step(next)) : 0;
  }

  draw() {
    const { gl, bytes, now, columns, rows } = this;
    for (let i = 0; i < now.length; i++) bytes[i] = Math.min(255, Math.max(0, now[i] * SCALE));
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, columns, rows, 0, gl.RGBA, gl.UNSIGNED_BYTE, bytes);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }
}
