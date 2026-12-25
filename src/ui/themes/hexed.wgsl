// A field of bytes that lies still until light falls on it: a violet wave from the left and a pink one
// from the right, which add up where they meet; the pointer; and one wave for what happens.
//
// own[0]: where the pointer's light is, how much of it is there, and the seconds since the first picture
// own[1]: the colour of an error, and 1 beside an open file, where words stand high up in a room

const GRID = vec2f(30.0, 26.0);
const APART = 360.0;   // from crest to crest, less in something small
const FAST = 900.0;    // points a second, for a wave that something set off

// Brightness is told by these where another palette is running.
fn violet() -> vec3f { return select(f.a0.rgb, vec3f(0.545, 0.361, 0.965), f.foreign > 0.5); }
fn pink() -> vec3f { return select(f.a1.rgb, vec3f(1.0, 0.361, 0.667), f.foreign > 0.5); }

// One of the picker, with its words on the left.
fn card() -> bool { return f.size.x < 300.0; }

// The room that p is in.
fn around(p: vec2f) -> vec4f {
  return f.rooms[max(room_at(p), 0)];
}

// How much ink of a digit is at p, and the middle of its byte.
fn digit(p: vec2f, room: vec4f) -> vec3f {
  let grid = select(GRID, vec2f(20.0, 18.0), card());
  let q = p - room.xy - select(vec2f(18.0, 16.0), vec2f(3.0), card());
  let cell = floor(q / grid);
  let at = q - cell * grid;
  let middle = p - at + vec2f(7.2, 8.0);
  if cell.x < 0.0 || cell.y < 0.0 || at.x >= 14.4 || at.y >= 16.0 { return vec3f(0.0, middle); }
  let byte = ((((u32(cell.y) * 0x9E37u) ^ (u32(cell.x) * 0x79B9u)) * 0x2545F491u) >> 13u) & 255u;
  let second = at.x >= 7.2;
  let value = select(byte >> 4u, byte & 15u, second);
  let uv = vec2f((f32(value) * 8.0 + clamp(at.x - select(0.0, 7.2, second), 0.1, 7.9)) / 128.0, at.y / 16.0);
  return vec3f(textureSampleLevel(picture, near, uv, 0.0).a, middle);
}

// How far q is from where each wave begins.
fn sources(q: vec2f) -> vec2f {
  return vec2f(distance(q, f.size * vec2f(-0.05, 0.15)), distance(q, f.size * vec2f(1.05, 0.85)));
}
fn hue(q: vec2f) -> vec3f {
  let d = sources(q);
  let c = mix(violet(), pink(), d.x / (d.x + d.y));
  // Where a program has crashed the waves have turned.
  return mix(c, f.own[1].rgb, select(0.0, smoothstep(0.0, 0.6, f.since), f.state > 3.5));
}

// The digits keep away from words: x, those that are always there; y, those in the pointer's light.
fn clear(q: vec2f, r: vec4f) -> vec2f {
  let size = r.zw - r.xy;
  if card() { return vec2f(smoothstep(0.62, 0.85, (q.x - r.x) / size.x), 0.0); }
  let middle = (r.xy + r.zw) / 2.0;
  if f.own[1].w > 0.5 {
    let top = r.y + min(0.28 * size.y, 120.0) - 4.0;
    let end = max(top + 110.0, middle.y + 50.0);
    let words = smoothstep(0.0, 70.0, sd_box(q - vec2f(middle.x, (top + end) / 2.0), vec2f(120.0, (end - top) / 2.0)));
    return vec2f(words, mix(0.15, 1.0, words));
  }
  // The quiet ones stand below the name.
  let words = smoothstep(-10.0, 50.0, sd_box(q - middle - vec2f(0.0, 70.0), vec2f(min(215.0, size.x / 2.0), 140.0)));
  let hush = clamp(distance(q, middle) / (330.0 * min(size.x / 900.0, 1.0)) - 0.45, 0.0, 1.0);
  return vec2f(hush * mix(0.35, 1.0, words), mix(0.2, 1.0, words));
}

fn ambient(p: vec2f) -> vec4f {
  let r = around(p);
  let d = digit(p, r);
  if d.x <= 0.0 { return vec4f(0.0); }
  let q = d.yz;
  // Each wave is strongest near where it begins, so at the sides one is seen by itself.
  let far = sources(q);
  let strong = exp(-1.5 * pow(far / (1.1 * f.size.x), vec2f(2.0)));
  let waves = strong * cos(TAU / (APART * clamp(f.size.x / 900.0, 0.35, 1.0)) * far - f.tau * vec2f(1.0, 0.83));
  let crest = 0.5 * pow(clamp((waves.x + waves.y) / 1.15, 0.0, 1.0), 1.8) + select(0.0, 0.4, card());
  // The first picture sets off one from the middle.
  let first = (distance(q, (r.xy + r.zw) / 2.0) - 0.8 * FAST * f.own[0].w) / 75.0;
  let ring = 0.8 * exp(-first * first - f.own[0].w / 0.8);
  let glow = f.own[0].z * pow(max(1.0 - distance(q, f.own[0].xy) / 190.0, 0.0), 2.0);
  let shown = clear(q, r);
  let color = mix(vec3f(0.082, 0.075, 0.102), hue(q), min(crest + ring + 0.75 * glow, 1.0));
  return vec4f(color, 1.0) * (d.x * max(shown.x, glow * 0.6 * shown.y));
}

// One wave for a file that was opened, for a jump and for a crash: digits light up where there is room
// for them, and behind text it is only a breath of light.
fn moment(p: vec2f) -> vec4f {
  let r = around(p);
  let roomy = smoothstep(0.1, 0.3, room(p));
  let d = digit(p, r);
  let q = mix(p, d.yz, step(0.5, roomy));
  let least = select(f.limit.rgb, 1.0 - f.limit.rgb, f.light > 0.5);
  var ink = vec3f(0.0);
  var air = vec3f(0.0);
  for (var i = 0; i < 16; i++) {
    let e = f.events[i];
    let kind = e.what.x;
    if kind == 0.0 { break; }
    var start = e.place.xy;
    var c = hue(q);
    if kind == 5.0 {
      // It sets out violet where one was and is pink where one is now.
      start = e.place.zw;
      c = mix(violet(), pink(), smoothstep(0.0, max(distance(e.place.xy, start), 1.0), distance(q, start)));
    } else if kind == 11.0 {
      c = f.own[1].rgb;
    } else if kind != 1.0 {
      continue;
    }
    // Steep in front, with a wake behind.
    let x = distance(q, start) - FAST * e.what.y;
    let front = x / select(110.0, 34.0, x > 0.0);
    let light = c * exp(-front * front - e.what.y / 0.4);
    let level = least / max(c, vec3f(0.01));
    ink += light;
    air += light * min(min(level.x, level.y), level.z);
  }
  return vec4f(mix(air, ink * 0.6 * d.x * clear(q, r).x, roomy), roomy * d.x * min(luma(ink), 1.0));
}
