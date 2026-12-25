// A black hole of mass 1, and what of the file circles it. How light bends round it never changes, so that is
// worked out once; what is drawn in every frame is where each pixel's path meets the disc, and the sky.
//
// own[0]     middle of the hole, points for one mass (0: there is none), how bright it is
// own[1]     turned further, front of the rings that have come in, inner edge, how bright the photon ring is
// own[2]     how bright the brightest pixel is, how much of the stars is seen, points for a radian of sky, satellites
// own[3..15] light of the 48 rings
// own[15..21] satellites: how far out on the disc, 6 to 20; below that they fall
// own[21]    box that stays free of stars

const TILT = vec2f(0.99026807, 0.13917310);  // sine and cosine of 82 degrees
// What is baked: right half only, the left one is its mirror.
const SIDE = 24.0;
const TOP = 13.0;
const HIGH = 24.5;
const RINGS = 48.0;
const INNER = 6.0;
const OUTER = 20.0;
// The edge of the shadow, the square root of 27.
const EDGE = 5.196152;

struct Baked {
  @location(0) hits: vec4f,  // where the first two crossings of the disc are, as (x, y) / r^2
  @location(1) sky: vec4f,   // where it goes in the end, and whether it is swallowed
}

fn wrapped(d: vec3f) -> vec2f {
  // Middle of the square is straight ahead, so that its folds lie behind the eye.
  let v = d.xy / (abs(d.x) + abs(d.y) + abs(d.z));
  if d.z <= 0.0 { return v; }
  return (1.0 - abs(v.yx)) * select(vec2f(-1.0), vec2f(1.0), v >= vec2f(0.0));
}
fn unwrapped(v: vec2f) -> vec3f {
  let z = 1.0 - abs(v.x) - abs(v.y);
  if z >= 0.0 { return normalize(vec3f(v, -z)); }
  return normalize(vec3f((1.0 - abs(v.yx)) * select(vec2f(-1.0), vec2f(1.0), v >= vec2f(0.0)), -z));
}

fn bake(at: vec2f) -> Baked {
  let u = at / 1024.0;
  // From so far that every path begins above the plane of the disc. Else the first crossing would be another
  // one on both sides of a line.
  var x = vec3f(u.x * SIDE, TOP - u.y * HIGH, 220.0);
  var v = vec3f(0.0, 0.0, -1.0);
  let n = vec3f(0.0, TILT.x, TILT.y);
  let e = vec3f(0.0, TILT.y, -TILT.x);
  let c = cross(x, v);
  let pull = -3.0 * dot(c, c);
  var hits = vec4f(0.0);
  var met = 0;
  var swallowed = 0.0;
  for (var i = 0; i < 300; i++) {
    let r = length(x);
    let d = clamp(0.07 * (r - 1.6), 0.03, 14.0);
    v += pull * x / (r * r * r * r * r) * d * 0.5;
    let y = x + v * d;
    let s = length(y);
    v += pull * y / (s * s * s * s * s) * d * 0.5;
    let above = dot(x, n);
    let below = dot(y, n);
    if above * below < 0.0 && met < 2 {
      let p = mix(x, y, above / (above - below));
      let q = vec2f(p.x, dot(p, e)) / dot(p, p);
      if met == 0 { hits = vec4f(q, hits.zw); } else { hits = vec4f(hits.xy, q); }
      met++;
    }
    x = y;
    if s < 2.02 {
      swallowed = 1.0;
      // What is not met any more is as good as met at the horizon. A jump to far away would be a bright seam.
      let q = vec2f(x.x, dot(x, e));
      let last = 0.5 * q / max(length(q), 1e-4);
      if met == 0 { hits = vec4f(last, last); } else if met == 1 { hits = vec4f(hits.xy, last); }
      break;
    }
    if s > 220.0 && dot(x, v) > 0.0 { break; }
  }
  return Baked(hits, vec4f(wrapped(normalize(v)), swallowed, 1.0));
}

// Where a path through p, in masses from the middle with y up, crosses the disc. Mirrored on the left.
fn crossings(p: vec2f) -> vec4f {
  let q = textureSampleLevel(baked0, near, vec2f(abs(p.x) / SIDE, (TOP - p.y) / HIGH), 0.0);
  let side = select(1.0, -1.0, p.x < 0.0);
  return q * vec4f(side, 1.0, side, 1.0);
}

// Noise round a ring, the same again after a whole turn. It fades into its mean where it gets finer than a pixel.
fn lumps(w: f32, m: f32, seed: f32, wide: f32) -> f32 {
  let z = w * m;
  let i = floor(z);
  let t = z - i;
  let a = hash(i + seed);
  let b = hash(select(i + 1.0, 0.0, i + 1.0 >= m) + seed);
  return mix(0.5, mix(a, b, t * t * (3.0 - 2.0 * t)), smoothstep(1.0, 0.35, wide * m));
}

fn share(j: f32) -> f32 {
  let i = u32(clamp(j, 0.0, RINGS - 1.0));
  return f.own[3u + i / 4u][i % 4u];
}

// Light of one ring at a place on its way round, 0 to 1.
fn ring(j: f32, turn: f32, wide: f32) -> f32 {
  let r = INNER + (j + 0.5) / RINGS * (OUTER - INNER);
  let w = fract(turn - (f.tau + f.own[1].x) * pow(r, -1.5) / TAU);
  let c = 0.5 * lumps(w, 14.0, j * 57.0 + 14.0, wide) + 0.3 * lumps(w, 45.0, j * 57.0 + 45.0, wide) + 0.2 * lumps(w, 140.0, j * 57.0 + 140.0, wide);
  let e = share(j);
  return (0.10 + 0.90 * e) * (0.22 + 2.6 * c * c) * smoothstep(0.0, 0.05, e);
}

// How bright the disc is where a path meets it. dx and dy: where those of the pixels beside it do.
fn disc(q: vec2f, dx: vec2f, dy: vec2f, across: f32) -> f32 {
  let r = 1.0 / max(length(q), 1e-4);
  if r <= f.own[1].z || r >= 22.0 { return 0.0; }
  let step_r = max(abs(1.0 / max(length(dx), 1e-4) - r), abs(1.0 / max(length(dy), 1e-4) - r));
  let turn = atan2(q.y, q.x) / TAU;
  let wide = max(length(dx * r - q * r), length(dy * r - q * r)) / TAU;
  let s = clamp((r - INNER) / (OUTER - INNER), 0.0, 0.9999) * RINGS;
  let ds = max(step_r / (OUTER - INNER) * RINGS, 0.02);
  // Two rings share the pixel at their seam.
  let j = floor(s - 0.5);
  let t = clamp((s - 0.5 - j - 0.5) / ds + 0.5, 0.0, 1.0);
  var l = 0.0;
  if t < 1.0 { l += (1.0 - t) * ring(max(j, 0.0), turn, wide); }
  if t > 0.0 { l += t * ring(j + 1.0, turn, wide); }
  // Rings finer than two pixels would make patterns of their own.
  let soft = smoothstep(0.4, 0.85, ds);
  if soft > 0.0 {
    let more = ring(max(j - 1.0, 0.0), turn, wide) + ring(max(j, 0.0), turn, wide) + ring(j + 1.0, turn, wide) + ring(j + 2.0, turn, wide);
    l = mix(l, more * 0.25, soft);
  }
  // A hairline between them, where there is room for one.
  let line = abs(s - round(s));
  l *= 1.0 - 0.45 * smoothstep(0.12 + ds * 0.5, 0.0, line) * smoothstep(0.35, 0.12, ds);
  let heat = pow(r, -3.0) * (1.0 - sqrt(INNER / max(r, INNER))) / 0.0002624;
  let rim = pow(clamp((22.0 - r) / 9.0, 0.0, 1.0), 1.5);
  // What comes towards the eye is brighter than what goes away from it.
  let g = sqrt(1.0 - 3.0 / r) / (1.0 + pow(r, -1.5) * across * TILT.x);
  let come = smoothstep(f.own[1].y, f.own[1].y + 2.0, r);
  return 1.2 * heat * rim * l * g * g * g * g * come * smoothstep(f.own[1].z, f.own[1].z + 0.6, r);
}

// How much of what lies behind it the disc hides, also where it is dark.
fn solid(q: vec2f) -> f32 {
  let r = 1.0 / max(length(q), 1e-4);
  return 0.95 * smoothstep(21.0, 17.0, r) * smoothstep(f.own[1].z, f.own[1].z + 0.6, r) * smoothstep(f.own[1].y, f.own[1].y + 2.0, r) * min(f.own[0].w, 1.0);
}

struct Moons { light: f32, cover: f32, gap: f32 }

// Satellites where a path meets the disc: round, however bent their light is. Each sweeps a gap clear behind it.
fn satellites(q: vec2f, dx: vec2f, dy: vec2f) -> Moons {
  let p = q / max(dot(q, q), 1e-6);
  let a = dx / max(dot(dx, dx), 1e-6) - p;
  let b = dy / max(dot(dy, dy), 1e-6) - p;
  let det = a.x * b.y - a.y * b.x;
  var out = Moons(0.0, 0.0, 0.0);
  if abs(det) < 1e-9 { return out; }
  let out_here = length(p);
  // Far outside a path may meet the plane of the disc anywhere, and one that is swallowed never does.
  if out_here > 24.0 || out_here < 2.05 { return out; }
  let turn = atan2(p.y, p.x);
  let pixel = max(abs(length(p + a) - out_here), abs(length(p + b) - out_here));
  let half = max(0.17, 0.6 * pixel);
  let size = clamp(0.25 * f.own[0].z, 1.1, 2.3);
  for (var i = 0u; i < u32(f.own[2].w); i++) {
    let r = f.own[15u + i / 4u][i % 4u];
    // Falling, it goes round faster and faster.
    let w = hash(f32(i) * 3.7 + 1.0) * TAU + (f.tau + f.own[1].x) * pow(max(r, INNER), -1.5) + 9.0 * max(1.0 - r / INNER, 0.0);
    let d = r * vec2f(cos(w), sin(w)) - p;
    let off = length(vec2f(d.x * b.y - d.y * b.x, a.x * d.y - a.y * d.x) / det) / f.scale;
    out.light = max(out.light, smoothstep(size + 0.5, size - 0.5, off));
    out.cover = max(out.cover, smoothstep(size + 1.6, size + 0.2, off));
    let behind = fract((w - turn) / TAU) * TAU;
    out.gap = max(out.gap, 0.17 / half * smoothstep(1.5 * half, 0.5 * half, abs(out_here - r)) * exp(-behind / 1.3));
  }
  return out;
}

// The sky turns round the axis of the disc. d: the direction, p: the same as seen a pixel further.
fn stars(d: vec3f, wide: f32) -> f32 {
  let up = vec3f(0.0, TILT.x, TILT.y);
  let away = vec3f(0.0, TILT.y, -TILT.x);
  let grid = vec2f(96.0, 44.0);
  let turned = f.tau * 0.0009;
  let at = vec2f((atan2(d.x, dot(d, away)) - turned) / TAU + 0.5, dot(d, up) * 0.5 + 0.5);
  let cell = floor(at * grid);
  let col = cell.x - floor(cell.x / grid.x) * grid.x;
  // While a program is recorded the shutter stays open.
  let trail = min(f.steps / 2000.0 / 57.3, 1.05);
  let more = i32(ceil(trail / TAU * grid.x));
  var l = 0.0;
  for (var k = 0; k <= more; k++) {
    let c = vec2f(col + f32(k), cell.y);
    let own = vec2f(c.x - floor(c.x / grid.x) * grid.x, c.y);
    if hash2(own + 0.5) > 0.36 { continue; }
    let s = (vec2f(cell.x + f32(k), cell.y) + 0.2 + 0.6 * vec2f(hash2(own + 7.3), hash2(own + 13.1))) / grid;
    let h = hash2(own + 23.7);
    let big = 0.48 + 0.5 * h * h * h * h;
    var turn = (s.x - at.x) * TAU;
    turn = max(turn - trail, 0.0) + min(turn, 0.0);
    let height = (s.y - at.y) * 2.0;
    let round = sqrt(max(1.0 - dot(d, up) * dot(d, up), 0.01));
    let off = vec2f(turn * round, height / round) / (wide * big);
    l = max(l, (0.18 + 0.75 * h * h * h * h) * (1.0 - 0.45 * trail) * exp(-0.5 * dot(off, off)));
  }
  // Round the axis they would crowd.
  return l * smoothstep(0.985, 0.95, abs(dot(d, up)));
}

struct Seen { light: f32, sky: vec3f, wide: f32, clear: f32 }

fn hole(p: vec2f) -> Seen {
  let far = 1.0 / f.own[2].z;
  let m = f.own[0].z;
  let straight = vec3f((p - f.own[0].xy) * vec2f(1.0, -1.0) * far, -1.0);
  // Far from the middle a pixel is less of the sky.
  let px = far / f.scale / length(straight);
  if m < 0.5 { return Seen(0.0, normalize(straight), px, 1.0); }
  let at = (p - f.own[0].xy) * vec2f(1.0, -1.0) / m;
  let b = length(at);
  // What is baked ends here, and goes over into the same angle as a series before that.
  let left = min(SIDE - abs(at.x), min(TOP - at.y, at.y - TOP + HIGH)) - 0.1;
  let bent = (4.0 + (11.78 + (42.67 + (170.1 + 716.8 / b) / b) / b) / b) / b;
  let outside = Seen(0.0, normalize(vec3f(straight.xy - at / b * sin(bent), -cos(bent))), 1.2 * px * (1.0 + 4.0 * f.own[2].z / (m * b * b)), 1.0);
  if left <= 0.0 { return outside; }
  let one = 1.0 / (m * f.scale);
  let q = crossings(at);
  let dx = crossings(at + vec2f(one, 0.0));
  let dy = crossings(at + vec2f(0.0, one));
  let uv = vec2f(abs(at.x) / SIDE, (TOP - at.y) / HIGH);
  let sky = textureSampleLevel(baked1, near, uv, 0.0);
  let clear = smoothstep(0.55, 0.05, sky.z);
  let mirror = vec3f(select(1.0, -1.0, at.x < 0.0), 1.0, 1.0);

  let bright = f.own[0].w;
  let first = min(disc(q.xy, dx.xy, dy.xy, at.x) * bright, 40.0);
  var light = first;
  var through = 1.0 - 0.92 * clamp(3.0 * first, 0.0, 1.0);
  let sat = u32(f.own[2].w);
  if sat > 0u {
    let s = satellites(q.xy, dx.xy, dy.xy);
    light = light * (1.0 - 0.9 * s.gap) * (1.0 - s.cover) + 3.5 * s.light;
    through *= 1.0 - s.cover;
  }
  // The ring of light that has gone round the hole, and after a crash the gap in it at one o'clock.
  let wide = max(0.045, 0.75 * one);
  let off = (b - EDGE) / wide;
  var edge = exp(-off * off) * (0.75 - 0.35 * at.x / EDGE) + 0.10 * exp(-abs(b - EDGE) / 0.35) * step(EDGE, b);
  if f.state > 3.5 {
    let away = abs(atan2(at.y, at.x) - PI / 3.0);
    let open = smoothstep(0.15, 0.6, f.since) * 0.35;
    edge *= smoothstep(open - 0.03, open + 0.03, away + step(open, 0.001));
  }
  light += through * edge * f.own[1].w;
  let second = min(disc(q.zw, dx.zw, dy.zw, at.x) * bright, 40.0);
  light += through * second;
  through *= 1.0 - 0.92 * clamp(3.0 * second, 0.0, 1.0);

  let d = unwrapped(sky.xy) * mirror;
  let e = unwrapped(textureSampleLevel(baked1, near, uv + vec2f(one / SIDE, 0.0), 0.0).xy) * mirror;
  let g = unwrapped(textureSampleLevel(baked1, near, uv + vec2f(0.0, one / HIGH), 0.0).xy) * mirror;
  let spread = max(px, 1.2 * max(distance(d, e), distance(d, g)));
  // Where the whole sky is pressed into a thin ring its stars would only be noise.
  let inside = smoothstep(0.0, 3.0, left);
  let way = normalize(mix(outside.sky, normalize(d + vec3f(straight.xy, 0.0)), inside));
  return Seen(light, way, mix(outside.wide, spread, inside), clear * through * (1.0 - solid(q.xy)) * (1.0 - solid(q.zw)) * smoothstep(12.0, 3.0, spread / px));
}

fn ambient(p: vec2f) -> vec4f {
  let s = hole(p);
  var l = 1.0 - exp(-1.15 * s.light);
  // Where writing stands there are no stars.
  let box = f.own[21];
  let free = smoothstep(-6.0, 130.0, sd_box(p - (box.xy + box.zw) * 0.5, (box.zw - box.xy) * 0.5));
  if s.clear > 0.01 && f.own[2].y > 0.0 && free > 0.0 {
    // The pointer has a little mass too.
    let to = p - f.pointer;
    let away = to / max(dot(to, to), 60.0) * 420.0 / f.own[2].z;
    let d = normalize(s.sky - vec3f(away.x, -away.y, 0.0));
    l += stars(d, s.wide) * s.clear * f.own[2].y * free * (1.0 - l);
  }
  l = max(pow(clamp(l, 0.0, 1.0), 0.55), circles(p)) * f.own[2].x;
  return vec4f(vec3f(l), l);
}

// What of a circle that goes out is at p: once everything has fallen in, and after a crash.
fn circles(p: vec2f) -> f32 {
  var l = 0.0;
  for (var i = 0; i < 16; i++) {
    let e = f.events[i];
    if e.what.x == 0.0 { break; }
    let saved = e.what.x == 3.0;
    if !(saved || e.what.x == 11.0) { continue; }
    let age = e.what.y - select(0.0, 0.55, saved);
    if age <= 0.0 { continue; }
    // From the hole, if there is one.
    let start = select(e.place.xy, f.own[0].xy, saved && f.own[0].z > 0.5);
    let off = (distance(p, start) - 1400.0 * age) / 2.0;
    l = max(l, 0.8 * exp(-off * off) * exp(-age / 0.25));
  }
  return l;
}

// Only behind dense views. Elsewhere it is part of the background, or the two together would be too bright.
fn moment(p: vec2f) -> vec4f {
  // As bright as is allowed there, and no brighter: what is cut off would be a wide band.
  let l = 0.28 * circles(p) * smoothstep(0.3, 0.2, room(p));
  return vec4f(vec3f(l), l);
}
