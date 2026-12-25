// Iron filings on paper. They lie along the field of a few poles and swing like needles when one of them
// moves. `feed` in filings.rs works out the poles, this says how a filing lies.
//   own[0..8]   where the first pole was, a thirtieth of a second apart, newest first
//   own[8..20]  poles: place, charge, and how far round it the paper is bare
//   own[20]     number of poles, ink, seconds since the filings were strewn, how much is seen behind text
//   own[21]     a save: from where, its age, how flat they lie then
//   own[22]     an edit: where, its age
//   own[23]     a crash: where, how far it has come, how much of it is left
//   own[24]     a push: from where, its age, how strong
//   own[25]     the mark of the start screen: its middle, and 1 if there is one
//   own[26]     how much a program runs, how far a search is, how strong that pole is
//   own[27]     a pole that is shown: place, size, how much of it

const CELL = 9.0;
const LINES = 28.0;  // from a pole of charge 1

// A field takes time to get somewhere, just under half a second to the far corner.
fn late(d: f32) -> f32 {
  return 0.45 * d / length(f.size);
}
// Of a needle that was let go: 1 before, then to 0, beyond, and back.
fn swing(t: f32) -> f32 {
  return select(exp(-10.9 * t) * cos(23.6 * t), 1.0, t < 0.0);
}

fn past(i: i32) -> vec2f {
  let two = f.own[i / 2];
  return select(two.zw, two.xy, i % 2 == 0);
}

// What a pole adds at a distance: the field, and the angle its lines are counted by.
fn pull(d: vec2f, charge: f32) -> vec3f {
  let r = dot(d, d);
  if r < 0.01 { return vec3f(0.0); }
  return charge * vec3f(d / (r + 400.0), atan2(d.y, d.x));
}

fn hash4(cell: vec2f, layer: u32) -> vec4f {
  var v = vec4u(bitcast<vec2u>(vec2i(cell)), layer, 77u) * 1664525u + 1013904223u;
  for (var i = 0; i < 2; i++) {
    v.x += v.y * v.w; v.y += v.z * v.x; v.z += v.x * v.y; v.w += v.y * v.z;
    v ^= v >> vec4u(16u);
  }
  return vec4f(v) / 4294967295.0;
}

// How much ink there is at p.
fn filings(p: vec2f) -> f32 {
  let shape = f.own[20];
  var sum = vec3f(0.0);
  var bare = 1.0;
  for (var i = 0; i < i32(shape.x); i++) {
    let pole = f.own[8 + i];
    var d = p - pole.xy;
    if i == 0 {
      let at = clamp(late(length(d)) * 30.0, 0.0, 14.99);
      d = p - mix(past(i32(at)), past(i32(at) + 1), fract(at));
    }
    sum += pull(d, pole.z);
    bare *= smoothstep(pole.w, pole.w + 5.0, length(d) + 0.01);
  }

  // A magnet turns in every free room while a program runs, and one goes down the map during a search.
  let more = f.own[26];
  if more.x > 0.004 || more.z > 0.004 {
    var turns = false;
    for (var i = 0; i < 24; i++) {
      let w = f.weights[i / 4][i % 4];
      if w < 0.0 { break; }
      let r = f.rooms[i];
      let half = (r.zw - r.xy) * 0.5;
      let c = r.xy + half;
      // What is quiet lies inside of a room and comes behind it.
      if w > 0.0 && !turns && all(abs(p - c) < half) {
        turns = true;
        let to = min(half.x, half.y) * 0.62 * vec2f(cos(f.tau * TAU), sin(f.tau * TAU));
        sum += pull(p - c - to, more.x) - pull(p - c + to, more.x);
      }
      // The map is the one room that is let through nowhere.
      if w == 0.0 && half.y > 3.0 * half.x {
        sum += pull(p - vec2f(c.x, mix(r.y, r.w, more.y)), more.z);
      }
    }
  }

  let strength = smoothstep(0.0003, 0.0045, length(sum.xy));
  let near = smoothstep(0.006, 0.02, length(sum.xy));
  var lies = atan2(sum.y, sum.x);
  // They have no head, so they turn the shorter way.
  lies -= PI * round(lies / PI);

  let push = f.own[24];
  if push.w > 0.0 {
    let d = distance(p, push.xy);
    let t = push.z - late(d);
    if t > 0.0 { lies += push.w * exp(-10.9 * t) * sin(23.6 * t) * min(1.0, 160.0 / d); }
  }
  let save = f.own[21];
  if save.w > 0.0 {
    let t = save.z - late(distance(p, save.xy)) * 0.8;
    lies *= 1.0 - save.w * select(smoothstep(0.0, 0.22, t), swing(t - 0.37), t > 0.37);
  }
  let edit = f.own[22];
  let touched = select(0.0, 1.2 * exp(-10.9 * edit.z) * sin(23.6 * edit.z) * smoothstep(120.0, 20.0, distance(p, edit.xy)), edit.w > 0.0);
  let crash = f.own[23];
  let broken = crash.w * smoothstep(0.0, 70.0, crash.z - distance(p, crash.xy));
  // Strewn first, then the magnet comes.
  let order = max(swing(shape.z - 0.32 - late(distance(p, f.own[8].xy))), broken);

  // Room for what is written on the start screen.
  let mark = f.own[25];
  if mark.z > 0.0 {
    let low = f.rooms[0].y + f.rooms[0].w - mark.y;
    let tall = (low - mark.y) * 0.5;
    // The files opened last are wider than the line above them.
    let d = (p - vec2f(mark.x, mark.y + tall + 24.0)) / vec2f(select(150.0, 222.0, tall > 80.0), tall);
    let words = pow(dot(d * d * d * d, vec2f(1.0)), 0.25);
    bare *= smoothstep(1.0, 1.6, words) * smoothstep(34.0, 58.0, distance(p, mark.xy));
  }
  if bare < 0.01 { return 0.0; }

  let turned = LINES / TAU * vec2f(-sum.y, sum.x);
  let line = LINES / TAU * sum.z;
  var ink = 0.0;
  for (var k = 0u; k < 3u; k++) {
    let q = p + vec2f(f32(k) * 4.5 - f32(k / 2u) * 6.9, f32(k) * 2.2 + f32(k / 2u) * 1.3);
    let first = floor(q / CELL - 0.5);
    for (var n = 0u; n < 4u; n++) {
      let cell = first + vec2f(f32(n & 1u), f32(n >> 1u));
      let h = hash4(cell, k);
      // From the filing to here.
      let d = q - (cell + 0.5 + 0.5 * (h.xy - 0.5)) * CELL;
      if dot(d, d) > 49.0 { continue; }
      let g = fract(h.zwxy * 61.7 + h.yxwz * 17.3);
      // They gather along lines, the more so the stronger the field.
      let along = abs(fract(line - dot(turned, d)) - 0.5) * 2.0;
      let there = (0.26 + 0.74 * strength * smoothstep(0.35, 0.8, along)) * bare * smoothstep(0.0, 0.34, shape.z);
      let seen = smoothstep(-0.03, 0.03, there - h.z);
      if seen == 0.0 { continue; }
      let a = lies + 0.35 * (h.w - 0.5) + (g.x - 0.5) * (PI * order + touched);
      let c = vec2f(cos(a), sin(a));
      let u = dot(d, c);
      let v = d.y * c.x - d.x * c.y;
      // Long ones and dust, all of them thinner at their ends.
      let half = 1.8 + 4.0 * g.y * (1.0 - 0.3 * f32(k));
      let thick = (0.5 + 0.35 * g.z) * (1.0 - 0.45 * min(1.0, u * u / (half * half)));
      let far = length(vec2f(max(abs(u) - half, 0.0), v)) - thick;
      let cover = clamp(0.5 - far * f.scale, 0.0, 1.0);
      ink = max(ink, cover * seen * (0.34 + 0.66 * strength) * (0.85 + 0.4 * near));
    }
  }
  return ink * shape.y;
}

fn ambient(p: vec2f) -> vec4f {
  let ink = filings(p);
  let pole = f.own[27];
  let c = clamp(0.5 + (pole.z - distance(p, pole.xy)) * f.scale, 0.0, 1.0) * pole.w;
  // The far pole is blue, like everything that is only referred to.
  let blue = vec3f(0.114, 0.294, 0.620);
  return vec4f(mix(f.ink.rgb * ink, blue, c), mix(ink, 1.0, c));
}

// Behind text only what happens shows the field, and only where no room shows it already.
fn moment(p: vec2f) -> vec4f {
  let edit = f.own[22];
  let round = edit.w * smoothstep(125.0, 60.0, distance(p, edit.xy)) * smoothstep(0.0, 0.05, edit.z) * smoothstep(0.6, 0.3, edit.z);
  let seen = max(f.own[20].w, round);
  if seen < 0.01 { return vec4f(0.0); }
  let free = 1.0 - smoothstep(0.0, 0.1, room(p));
  if free == 0.0 { return vec4f(0.0); }
  let ink = filings(p) * seen * free;
  return vec4f(f.ink.rgb * ink, ink);
}
