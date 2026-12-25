// A slice of rock between crossed polarisers. The picture holds the colours that a crystal has there by
// its thickness, worked out in `thin.rs`; the thickness is the entropy of the file. Each grain goes dark
// four times while the stage turns once. `bake` lays the grains, which stay where they are; what changes
// is how thick they are, how far they have grown out of the melt, and the angle.
//
// own: 0 turn of the stage beyond tau in degrees, how far it had melted when the program stopped
//      1 the name on the start screen: its middle, the top of what is written, 1 if it is there
//      2 to 5 the colours of an edit, a breakpoint, an error and the next instruction
//      6 where the program stopped, and how thick the crystals are that flash at both ends of a jump

const THICKEST = 2400.0;  // nanometres at the right end of the picture
const LIGHT = 0.42;

struct Baked {
  @location(0) a: vec4f,  // the grain, how far from its edge, how far from its middle
  @location(1) b: vec4f,  // the way to its middle, which twin is here from -1 to 1, 1 for a large crystal
}

// By chance, 0 to 1, out of whole numbers: a sine would give other crystals on every card.
fn h(c: vec2f, s: f32) -> f32 {
  var x = (u32(i32(c.x)) * 0x9E3779B1u) ^ (u32(i32(c.y)) * 0x85EBCA77u) ^ (u32(s) * 0xC2B2AE3Du);
  x = (x ^ (x >> 15u)) * 0x2C1B3C6Du;
  x = (x ^ (x >> 12u)) * 0x297A2D39u;
  return f32((x ^ (x >> 15u)) >> 8u) / 16777216.0;
}
fn turned(v: vec2f, a: f32) -> vec2f {
  return vec2f(v.x * cos(a) + v.y * sin(a), v.y * cos(a) - v.x * sin(a));
}
// Points across a cell: smaller in the cards of the picker.
fn cell() -> f32 {
  return 62.0 * clamp(min(f.size.x, f.size.y) / 420.0, 0.34, 1.0);
}

fn bake(at: vec2f) -> Baked {
  let p = at / f.scale;
  let s = cell();
  let q = p / s;
  var id = vec2f(0.0);
  var seed = vec2f(0.0);
  var core = 9.0;
  var large = 0.0;
  // Large crystals with a form of their own: hexagons, laths and rhombs. The first of two that meet wins.
  let b = 4.8 * s;
  var most = -9.0;
  for (var j = -1; j <= 1; j++) {
    for (var i = -1; i <= 1; i++) {
      let c = floor(p / b) + vec2f(f32(i), f32(j));
      if h(c, 20.0) > 0.5 || most > 0.0 { continue; }
      let m = c + 0.2 + 0.6 * vec2f(h(c, 21.0), h(c, 22.0));
      let v = abs(turned(p / b - m, h(c, 2.0) * PI));
      let kind = h(c, 23.0);
      let long = select(select(1.5, 2.1 + 1.2 * h(c, 25.0), kind < 0.8), 1.0, kind < 0.4);
      let half = (0.2 + 0.2 * h(c, 24.0)) / sqrt(long);
      // Two pairs of faces: how far they are from the middle, and how far this is on the way there.
      var to = half * vec2f(1.0, long);
      var out = vec2f(v.y, v.x * 0.866 + v.y * 0.5);
      if kind >= 0.8 { to = half * vec2f(1.25, 1.7); out = vec2f(v.x * 0.5 + v.y * 0.866, v.x * 0.9); }
      let d = min(to.x - out.x, to.y - out.y);
      if d <= most { continue; }
      most = d;
      if d > 0.0 { id = c + 500.0; seed = m * b; core = 0.5 * max(out.x / to.x, out.y / to.y); large = 1.0; }
    }
  }
  var rim = abs(most) * b / s * 1.6;

  // Small grains fill what is left, and end where a large one begins.
  var second = 9.0;
  for (var j = -2; j <= 2 && large == 0.0; j++) {
    for (var i = -2; i <= 2; i++) {
      let c = floor(q) + vec2f(f32(i), f32(j));
      if h(c, 30.0) < 0.3 { continue; }
      let m = c + vec2f(h(c, 0.0), h(c, 1.0));
      let v = abs(turned(q - m, h(c, 2.0) * PI));
      let d = max(v.x * (0.42 + 0.5 * h(c, 3.0)), v.y * 0.95 + v.x * 0.12);
      if d < core { second = core; core = d; id = c; seed = m * s; } else { second = min(second, d); }
    }
  }
  if large == 0.0 { rim = min(rim, second - core); }

  // Twins: parts of one crystal that go dark at different angles, lying in slices that are never quite
  // as wide as the last, or two halves.
  let across = h(id, 2.0) * PI;
  let pitch = select(9.0 + 12.0 * h(id, 6.0), 18.0 + 26.0 * h(id, 6.0), large > 0.5) * s / 62.0;
  let way = (p.y - seed.y) * cos(across) - (p.x - seed.x) * sin(across);
  let n = floor(way / pitch);
  let slice = 0.22 + 0.56 * h(id * 16.0 + vec2f(n, 0.0), 7.0);
  let into = way - n * pitch;
  var twin = 0.0;
  if h(id, 5.0) < 0.3 { twin = clamp(min(into, slice * pitch - into) * 2.0 * f.scale, -1.0, 1.0); }
  else if h(id, 5.0) < 0.45 { twin = clamp(way * 2.0 * f.scale, -1.0, 1.0); }
  return Baked(vec4f(id, rim, core), vec4f(seed - p, twin, large));
}

struct Grain { id: vec2f, rim: f32, core: f32, seed: vec2f, twin: f32, large: bool }

fn grain(p: vec2f) -> Grain {
  let at = clamp(vec2i(p * f.scale), vec2i(0), vec2i(textureDimensions(baked0)) - 1);
  let a = textureLoad(baked0, at, 0);
  let b = textureLoad(baked1, at, 0);
  return Grain(a.xy, a.z, a.w, p + b.xy, b.z, b.w > 0.5);
}

fn color(thick: f32, dark: f32) -> vec3f {
  let c = textureSampleLevel(picture, near, vec2f((thick / THICKEST * 299.0 + 0.5) / 300.0, 0.5), 0.0).rgb;
  return c * pow(max(dark, 0.0), 1.0 / 2.2);
}

// The room that p is in, and how much is let through there. Narrow ones run along the map of the file.
struct Chamber { rect: vec4f, weight: f32, along: bool }
fn chamber(p: vec2f) -> Chamber {
  let i = room_at(p);
  if i < 0 { return Chamber(vec4f(0.0, 0.0, f.size), 0.0, false); }
  let r = f.rooms[i];
  return Chamber(r, f.weights[i / 4][i % 4], r.w - r.y > 4.0 * (r.z - r.x));
}

// How far crystals have grown at m, 0 to 1: what is written stands in the melt.
fn grown(m: vec2f, c: Chamber) -> f32 {
  if f.over > 0.5 || c.along { return 1.0; }
  let size = c.rect.zw - c.rect.xy;
  // Beside the bytes it grows out of the far edge.
  if c.weight <= 0.2 { return clamp((m.x - c.rect.z + 0.62 * size.x + 40.0) / (0.62 * size.x), 0.0, 1.0); }
  if min(size.x, size.y) < 200.0 && f.size.y < 200.0 {
    // A card, which is written on from the left.
    return clamp((m.x - 0.52 * size.x + 0.2 * (m.y - 0.5 * size.y)) / (0.5 * size.x), 0.0, 1.0);
  }
  let middle = (c.rect.xy + c.rect.zw) / 2.0;
  if f.own[1].z > 0.0 && f.own[1].y > c.rect.y && f.own[1].y < c.rect.w {
    let d = max(abs(m - vec2f(f.own[1].x, middle.y)) - vec2f(130.0, middle.y - f.own[1].y - 50.0), vec2f(0.0));
    let near = clamp(min(size.x / 1000.0, size.y / 640.0), 0.2, 1.0);
    // A list of files is as wide in a small window. With one all of it is higher, if there is room for that.
    let margin = select(90.0 * near, 90.0, middle.y - f.own[1].y > 100.0 || size.y < 240.0);
    return clamp((length(d) - margin) / (330.0 * near), 0.0, 1.0);
  }
  // The start screen of another theme, whose name it keeps to itself.
  if c.weight > 0.6 {
    let d = max(abs(m - middle) - vec2f(210.0, 170.0), vec2f(0.0));
    return clamp((length(d) - 40.0) / 330.0, 0.0, 1.0);
  }
  // Something is written in an empty pane as well, at its upper third or in its middle.
  let top = min(c.rect.y + min(0.28 * size.y, 120.0), middle.y - 30.0);
  let bottom = max(c.rect.y + min(0.28 * size.y, 120.0) + 110.0, middle.y + 50.0);
  let d = max(abs(m - vec2f(middle.x, (top + bottom) / 2.0)) - vec2f(110.0, (bottom - top) / 2.0), vec2f(0.0));
  return clamp((length(d) - 10.0) / 150.0, 0.0, 1.0);
}

// Seconds since this last happened.
fn age_of(kind: f32) -> f32 {
  var age = 1e3;
  for (var i = 0; i < 16 && f.events[i].what.x != 0.0; i++) {
    if f.events[i].what.x == kind { age = f.events[i].what.y; }
  }
  return age;
}

// Thickness of the rock at y, and none where there are only zeroes.
fn thickness(y: f32, c: Chamber) -> f32 {
  var at = y / f.size.y;
  if c.along { at = (y - c.rect.y) / (c.rect.w - c.rect.y); }
  if f.file < 0.5 { return 80.0 + 1150.0 * pow(clamp(at, 0.0, 1.0), 1.2); }
  let e = at_file(clamp(at, 0.0, 1.0));
  return select(80.0 + 1150.0 * e.x, 0.0, e.y > 0.9);
}

// One grain of the section as the light comes through it. `up` is how far it has grown.
fn lit(p: vec2f, g: Grain, up: f32, thick: f32) -> vec3f {
  var full = up * (0.62 + 0.5 * h(g.id, 40.0));
  if g.large { full = up * 0.75 - 0.175; }
  full += 4.0 * smoothstep(0.8, 1.0, up);
  if full < g.core - 0.02 { return vec3f(0.0); }
  // Thin at the edge, so every grain is framed by the colours of all that is thinner than it.
  let wedge = smoothstep(-0.02, 0.2, min(g.rim, full - g.core));
  // What is touched is under stress, and stress colours a crystal like thickness does.
  let stress = exp(-distance(p, f.pointer) / 80.0) * f.amount;
  let inner = select(1.04 - 0.16 * g.core, 1.03 - 0.1 * g.core, g.large);
  let g_ = (thick * (0.75 + 0.5 * h(g.id, 8.0)) * inner + 620.0 * stress) * wedge;
  let bent = 0.08 * (sin(p.x / 53.0 + TAU * h(g.id, 10.0)) + sin((p.y - 0.4 * p.x) / 61.0 + TAU * h(g.id, 11.0)));
  let axis = h(g.id, 2.0) * PI + bent - radians(f.tau + f.own[0].x);
  // Both twins at once where one goes over into the other.
  let a = sin(2.0 * (axis + 0.14));
  let b = sin(2.0 * (axis - 0.14));
  var light = mix(b * b, a * a, 0.5 + 0.5 * g.twin);
  if g.twin == 0.0 { let one = sin(2.0 * axis); light = one * one; }
  if h(g.id, 9.0) < 0.14 { light *= 0.015; }
  return color(g_, mix(light, 1.0, 0.3 * stress) * LIGHT);
}

// Needles that turn slowly in the melt, and flash up whenever they come out of the dark.
fn needles(p: vec2f, thick: f32) -> vec3f {
  let s = 110.0;
  var out = vec3f(0.0);
  for (var j = -1; j <= 1; j++) {
    for (var i = -1; i <= 1; i++) {
      let c = floor(p / s) + vec2f(f32(i), f32(j));
      if h(c, 50.0) > 0.55 { continue; }
      let way = TAU * h(c, 51.0) + f.tau * 0.03;
      let m = (c + 0.5 + 0.4 * (vec2f(h(c, 52.0), h(c, 53.0)) - 0.5)) * s + 22.0 * vec2f(cos(way), sin(1.3 * way));
      let a = PI * h(c, 54.0) + 0.09 * f.tau * (h(c, 55.0) - 0.5);
      let v = abs(turned(p - m, a));
      let long = 5.0 + 11.0 * h(c, 56.0);
      let d = max(v.y - 1.3, (v.x - long) * 0.5 + v.y * 0.87);
      let light = sin(2.0 * (a - radians(f.own[0].x + 12.0)));
      out += color(thick * (0.5 + h(c, 57.0)), light * light * 0.6) * clamp(0.5 - d * f.scale, 0.0, 1.0);
    }
  }
  return out;
}

// Cracks run through q along multiples of 60 degrees. How far p is from the nearest, on which side of
// how many it lies, and 0 where they have not got to yet.
struct Crack { gap: f32, shift: vec2f }
fn cracks(p: vec2f, q: vec2f, age: f32) -> Crack {
  var out = Crack(1e3, vec2f(0.0));
  let reach = length(f.size) * smoothstep(0.0, 0.18, age);
  for (var i = 0; i < 9; i++) {
    let k = f32(i);
    let a = f32(i % 3) * PI / 3.0 + 0.2;
    let along = vec2f(cos(a), sin(a));
    let off = (hash(k + 3.0) - 0.5) * 300.0 * floor(k / 3.0);
    let v = p - q;
    let side = v.y * along.x - v.x * along.y - off;
    // Every other one ends where it meets the first.
    let t = dot(v, along) * select(1.0, -1.0, hash(k) < 0.5);
    if abs(t) > reach || (i > 2 && t < 0.0) { continue; }
    out.gap = min(out.gap, abs(side));
    out.shift += along * sign(side) * (0.6 + hash(k + 20.0));
  }
  return out;
}

// Ground thinner and thinner until the colours are right.
fn ground(thick: f32, age: f32) -> f32 {
  let left = max(1.0 - age / 0.9, 0.0);
  return min(thick * (1.0 + 0.9 * left * left), THICKEST);
}

fn front(q: vec2f, radius: f32) -> f32 {
  return clamp((radius - distance(q, f.own[6].xy)) / 160.0, 0.0, 1.0);
}

// Behind text as bright as may be, but in its own colour, which cutting it off there would cost.
fn held(c: vec3f, let_in: f32, room: Chamber) -> vec3f {
  if room.weight > 0.2 { return c; }
  let most = max(f.limit.rgb, vec3f(0.01)) / max(let_in, 0.001);
  let dim = c * min(most.b / 0.7, 1.0);
  let over = dim / most;
  return dim / max(max(over.r, max(over.g, over.b)), 1.0);
}

fn ambient(p: vec2f) -> vec4f {
  let room = chamber(p);
  if room.weight == 0.0 { return vec4f(0.0); }
  var q = p;
  var gap = 1.0;
  if f.state == 4.0 {
    let c = cracks(p, f.own[6].xy, f.since);
    q += c.shift * 3.0;
    gap = smoothstep(0.7, 1.7, c.gap);
  }
  let g = grain(q);
  var up = grown(g.seed, room);
  // The front of the crystals is never quite at rest.
  up += 0.16 * up * (1.0 - up) * sin(f.tau * 0.11 + TAU * h(g.id, 41.0));
  let melt = select(0.0, smoothstep(0.1, 0.45, f.since), f.state == 2.0);
  if f.state == 1.0 && f.own[0].y > 0.05 { up = min(up, max(front(g.seed, 1500.0 * f.since), 1.0 - f.own[0].y)); }
  // A file is opened: the whole section, which then melts from the middle out as far as it has to.
  let opened = age_of(1.0);
  up = max(up, clamp((0.8 + 0.5 * distance(g.seed, f.size / 2.0) / length(f.size) - opened) / 0.25, 0.0, 1.0));
  let thick = thickness(g.seed.y, room);
  var c = lit(q, g, up * (1.0 - melt), ground(thick, opened));
  if melt > 0.0 { c += needles(p, thick) * melt * smoothstep(0.0, 0.3, grown(p, room)); }

  // Saved: for a moment it is all one mineral. Not saved: it stays that way a little longer.
  let saved = age_of(3.0) / 0.3;
  let failed = age_of(4.0) / 0.5;
  var grey = max(sin(PI * clamp(saved, 0.0, 1.0)), 1.0 - smoothstep(0.7, 1.0, failed));
  if f.state == 4.0 { grey = 0.92; }
  if f.state == 3.0 { c *= mix(1.0, 0.16, smoothstep(0.0, 0.5, f.since)); }
  if room.along {
    let y = (g.seed.y - room.rect.y) / (room.rect.w - room.rect.y);
    let seen = at_seen(y);
    // What has run, and what was found, is bright whatever the angle.
    c = max(c, color(thick, 0.5) * max(seen.x, seen.z) * smoothstep(0.0, 0.1, g.rim));
  }
  return vec4f(held(mix(c, vec3f(luma(c)), grey) * gap, room.weight, room), 0.0);
}

// From a along a level line, then down to b at 60 degrees.
fn bend(p: vec2f, a: vec2f, b: vec2f) -> f32 {
  let k = vec2f(b.x - sign(b.x - a.x + 0.01) * abs(b.y - a.y) * 0.577, a.y);
  return min(sd_line(p, a, k), sd_line(p, k, b));
}

fn moment(p: vec2f) -> vec4f {
  if f.events[0].what.x == 0.0 { return vec4f(0.0); }
  let g = grain(p);
  let room = chamber(p);
  let edge = smoothstep(0.03, 0.09, g.rim);
  let thick = thickness(g.seed.y, room);
  var c = vec3f(0.0);
  for (var i = 0; i < 16; i++) {
    let e = f.events[i];
    let kind = e.what.x;
    let age = e.what.y;
    if kind == 0.0 { break; }
    let here = all(grain(e.place.xy).id == g.id);
    let d = distance(g.seed, e.place.xy);
    if kind == 1.0 && room.weight < 0.1 {
      c += lit(p, g, 1.0, ground(thick, age)) * (1.0 - smoothstep(0.6, 1.2, age));
    } else if kind == 2.0 && here {
      c += f.own[2].rgb * exp(-pow((g.rim - 0.1) / 0.05, 2.0)) * max(1.0 - age / 0.9, 0.0);
    } else if kind == 5.0 {
      let c5 = color(f.own[6].z, 0.8);
      let fade = max(1.0 - age / 0.7, 0.0);
      let there = all(grain(e.place.zw).id == g.id);
      if here || there { c += c5 * edge * fade; }
      c += c5 * clamp(1.6 - bend(p, e.place.zw, e.place.xy), 0.0, 1.0) * fade;
    } else if kind == 6.0 && room.along {
      let y = mix(room.rect.y, room.rect.w, e.what.w);
      c += f.a0.rgb * clamp(1.6 - abs(p.y - y), 0.0, 1.0) * max(1.0 - age / 1.2, 0.0);
    } else if kind == 8.0 || (kind == 10.0 && !here) {
      // It freezes from the next instruction outward.
      let ring = (d - 1500.0 * age) / 130.0;
      c += lit(p, g, 1.0, thick) * exp(-ring * ring);
    } else if kind == 10.0 {
      c += f.own[3].rgb * edge * max(1.0 - age / 1.1, 0.0);
    } else if kind == 9.0 && here {
      c += f.own[5].rgb * edge * 0.6 * max(1.0 - age / 0.5, 0.0);
    } else if kind == 11.0 {
      let k = cracks(p, e.place.xy, age);
      c += f.own[4].rgb * clamp(1.4 - k.gap, 0.0, 1.0) * (1.0 - smoothstep(0.5, 1.2, age));
    }
  }
  return vec4f(held(c, max(room.weight, f.dense.x), room), 0.0);
}
