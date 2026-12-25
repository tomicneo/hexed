// What every background is built on. The file of a theme comes behind this one and brings
//   fn ambient(p: vec2f) -> vec4f   what is always there; seen as far as a room lets it
//   fn moment(p: vec2f) -> vec4f    what events add; seen everywhere, faintly behind dense views
//   fn bake(p: vec2f) -> Baked      only with `Scene::bake`; p in pixels of the target
// p is in points from the upper left of the window. Colours are as they appear on screen, with what they
// hide of the ground in alpha: light on black needs none, ink on paper is all alpha.

struct Event {
  place: vec4f,  // where it is, and where it came from
  what: vec4f,   // which moment (1 open, 2 edit, 3 save, 4 fail, 5 jump, 6 search, 7 run, 8 stop, 9 step,
                 // 10 break, 11 crash, 12 exit, 13 learn; 0 for none), its age, strength and progress
}
struct Frame {
  size: vec2f, scale: f32, tau: f32,        // points, pixels per point, own time that slows down and stops
  pointer: vec2f, caret: vec2f,             // far away when there is none
  scroll: f32, speed: f32,                  // place in the file 0 to 1, rows a second
  state: f32, since: f32,                   // 0 no program, 1 stopped, 2 running, 3 ended, 4 crashed; for how long
  energy: f32, amount: f32, light: f32, foreign: f32,  // how much is going on; amount of motion; dark on light; whose palette
  file: f32, steps: f32, still: f32, over: f32,        // read so far; recorded steps; 1 for the still picture; 1 behind a dialog
  ground: vec4f, ink: vec4f, a0: vec4f, a1: vec4f, limit: vec4f,
  dense: vec4f,                             // x: least weight of moments
  events: array<Event, 16>,
  rooms: array<vec4f, 24>,                  // left, top, right, bottom; later ones win
  weights: array<vec4f, 6>,                 // -1 for no room
  own: array<vec4f, 32>,
}
@group(0) @binding(0) var<uniform> f: Frame;
@group(0) @binding(1) var near: sampler;
@group(0) @binding(2) var strip: texture_2d<f32>;  // 512 wide. Row 0: entropy, zeroes, text, high bytes. Row 1: ran, changed (half: by the user), matches, section
@group(0) @binding(3) var baked0: texture_2d<f32>;
@group(0) @binding(4) var baked1: texture_2d<f32>;
@group(0) @binding(5) var picture: texture_2d<f32>;

const PI = 3.14159265359;
const TAU = 6.28318530718;

fn hash(x: f32) -> f32 {
  return fract(sin(x * 127.1 + 311.7) * 43758.5453);
}
fn hash2(p: vec2f) -> f32 {
  return fract(sin(dot(p, vec2f(127.1, 311.7))) * 43758.5453);
}
fn noise(p: vec2f) -> f32 {
  let i = floor(p);
  let t = fract(p);
  let u = t * t * (3.0 - 2.0 * t);
  return mix(mix(hash2(i), hash2(i + vec2f(1.0, 0.0)), u.x), mix(hash2(i + vec2f(0.0, 1.0)), hash2(i + vec2f(1.0, 1.0)), u.x), u.y);
}
fn luma(c: vec3f) -> f32 {
  return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}
// How far p is from a line, and from the edge of a box.
fn sd_line(p: vec2f, a: vec2f, b: vec2f) -> f32 {
  let d = b - a;
  return length(p - a - d * clamp(dot(p - a, d) / max(dot(d, d), 1e-6), 0.0, 1.0));
}
fn sd_box(p: vec2f, half: vec2f) -> f32 {
  let d = abs(p) - half;
  return length(max(d, vec2f(0.0))) + min(max(d.x, d.y), 0.0);
}
// The file at y, 0 to 1.
fn at_file(y: f32) -> vec4f {
  return textureSampleLevel(strip, near, vec2f(y, 0.25), 0.0);
}
fn at_seen(y: f32) -> vec4f {
  return textureSampleLevel(strip, near, vec2f(y, 0.75), 0.0);
}

// How much of the background is let through at p. Rooms blend into what is around them.
fn room(p: vec2f) -> f32 {
  var w = 0.0;
  for (var i = 0; i < 24; i++) {
    let own = f.weights[i / 4][i % 4];
    if own < 0.0 { break; }
    let r = f.rooms[i];
    // Up to the edge of the window it stays whole.
    let inside = min(min(select(p.x - r.x, 99.0, r.x < 1.0), select(r.z - p.x, 99.0, r.z > f.size.x - 1.0)),
                     min(select(p.y - r.y, 99.0, r.y < 1.0), select(r.w - p.y, 99.0, r.w > f.size.y - 1.0)));
    w = mix(w, own, smoothstep(0.0, 24.0, inside));
  }
  return w;
}

// Which room p is in, -1 for none. One with its middle in a higher one is only the quiet place round the
// text there, which may be wider than the room.
fn room_at(p: vec2f) -> i32 {
  var at = -1;
  for (var i = 0; i < 24 && f.weights[i / 4][i % 4] >= 0.0; i++) {
    let r = f.rooms[i];
    if any(p < r.xy) || any(p >= r.zw) { continue; }
    if at >= 0 {
      let o = f.rooms[at];
      let m = (r.xy + r.zw) / 2.0;
      if all(m >= o.xy) && all(m < o.zw) && r.w - r.y < o.w - o.y { continue; }
    }
    at = i;
  }
  return at;
}

// Into the running palette. Light of another theme is told by its brightness alone, along the accent.
fn dress(c: vec4f) -> vec4f {
  if f.foreign < 0.5 { return c; }
  var l = clamp(luma(c.rgb), 0.0, 1.0);
  if f.foreign > 1.5 {
    // Ink on paper: the darker, the more. A thin line of light needs more of it than one of ink.
    l = clamp(c.a - luma(c.rgb), 0.0, 1.0);
    if f.light < 0.5 { l = sqrt(l); }
  }
  var hue = mix(f.a0.rgb, f.a1.rgb, smoothstep(0.15, 0.6, l));
  hue = mix(hue, f.ink.rgb, smoothstep(0.7, 1.0, l));
  // A dark accent would leave nothing to see on a dark ground.
  if f.light < 0.5 { hue = mix(hue, f.ink.rgb, clamp((0.3 - luma(hue)) / max(luma(f.ink.rgb) - luma(hue), 0.01), 0.0, 1.0)); }
  return vec4f(hue * l, l);
}

@vertex fn whole(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
  return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@fragment fn paint(@builtin(position) at: vec4f) -> @location(0) vec4f {
  let p = at.xy / f.scale;
  let w = room(p);
  let m = max(w, f.dense.x);
  var c = vec4f(0.0);
  if w > 0.002 { c = dress(ambient(p)) * w; }
  if m > 0.002 && f.energy > 0.0 {
    let e = dress(moment(p)) * m;
    c = vec4f(c.rgb * (1.0 - e.a) + e.rgb, c.a + e.a * (1.0 - c.a));
  }
  c = clamp(c, vec4f(0.0), vec4f(1.0));
  let dither = (hash2(at.xy) - 0.5) / 255.0;
  if f.over > 0.5 { return c; }
  // Behind text nothing is brighter than the limit, or darker on paper, whatever the theme comes up with.
  let free = smoothstep(0.2, 0.4, w);
  var out = f.ground.rgb * (1.0 - c.a) + c.rgb;
  if any(c > vec4f(0.0)) { out += dither; }
  if f.light > 0.5 {
    out = max(out, mix(f.limit.rgb, vec3f(0.0), free));
  } else {
    out = min(out, mix(f.limit.rgb, vec3f(1.0), free));
  }
  return vec4f(clamp(out, vec3f(0.0), vec3f(1.0)), 1.0);
}
