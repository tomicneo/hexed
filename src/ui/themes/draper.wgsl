// A plate turned on a lathe, lit by a hot wire. The wire is the hexagon of the logo on the start screen,
// the edge of a dialog behind one, and the line under the title bar everywhere else.
// What `feed` in draper.rs puts into f.own:
//   0  middle and radius of the hexagon (0 for the middle of everything), and how much hotter it is than at rest
//   1  heat of the caret inside it; where the text begins, half its width; heat of the program that runs
//   2  middle and half the size of the dialog
//   3  heat of the dialog's edge; how much a crash has taken, 0 to 1; 1 without the hexagon; height of the title bar

// Below this metal is dark.
const DRAPER = 798.0;

// The colour of metal at t kelvin. The accent runs from 1500 to 3400.
fn heat(t: f32) -> vec3f {
  let a = select(f.a0.rgb, vec3f(1.0, 0.416, 0.0), f.foreign > 0.5);
  let b = select(f.a1.rgb, vec3f(1.0, 0.773, 0.525), f.foreign > 0.5);
  let up = pow(clamp((t - 1500.0) / 1900.0, 0.0, 1.0), 0.75);
  // Redder the colder, if the accent is a warm one.
  let warm = step(a.g, a.r) * step(a.b, a.g);
  let low = mix(1.0, smoothstep(600.0, 1500.0, t) * 0.75 + 0.25, warm);
  return mix(mix(a * vec3f(1.0, low, 1.0), b, up), vec3f(1.0), 0.6 * smoothstep(3400.0, 6500.0, t));
}
// And how bright, 1 at 2400.
fn glow(t: f32) -> f32 {
  let i = max(t - DRAPER, 0.0) / 1602.0;
  return i * i;
}
fn lit(t: f32) -> vec3f {
  return heat(t) * glow(t);
}
// How bright groove `rho` is. The plate is a record of the open file: `s` is the place in it, 0 to 1.
fn groove(rho: f32, s: f32) -> f32 {
  let fine = rho / 1.6;
  let i = floor(fine);
  let a = mix(hash(i), hash(i + 1.0), smoothstep(0.2, 0.8, fract(fine)));
  let b = noise(vec2f(rho / 7.0, 3.0));
  let c = noise(vec2f(rho / 41.0, 9.0));
  let turned = 0.12 + 1.5 * a * a * b + 0.5 * c * a;
  if f.file < 0.5 { return turned; }
  let is = at_file(clamp(s, 0.0, 1.0));
  return turned * (0.25 + 1.5 * is.x * is.x) * (1.0 - 0.9 * is.y);
}

// What a groove mirrors of a wire that is `d` further out or in.
fn mirrored(d: f32, high: f32) -> f32 {
  let near = high * high / (d * d + high * high);
  return near * sqrt(near);
}

// The plate where light `e` of a wire at `t` arrives: a deep red first, gold where there is much.
fn metal(e: f32, t: f32) -> vec3f {
  return heat(clamp(900.0 + 2100.0 * sqrt(e), 900.0, max(t, 900.0))) * e;
}

// Fine scratches across the grooves, which make the light of a turned face run out in rays.
fn rays(u: vec2f, rho: f32) -> f32 {
  // The same above as below, so that there is no seam.
  let a = abs(atan2(u.y, u.x)) / TAU;
  let n = noise(vec2f(a * 340.0, floor(rho / 60.0) * 7.0 + 1.0));
  return 0.7 + 0.6 * n * n;
}

// x: distance to the hexagon round the middle with its points up and down. y: along the side, -1 to 1.
// z: how far out from the middle of that side.
fn hexagon(p: vec2f, r: f32) -> vec3f {
  let sector = floor(atan2(p.y, p.x) / (PI / 3.0) + 0.5) * PI / 3.0;
  let n = vec2f(cos(sector), sin(sector));
  let along = dot(p, vec2f(-n.y, n.x));
  let half = 0.5 * r;
  let out = vec2f(dot(p, n) - 0.8660254 * r, max(abs(along) - half, 0.0));
  return vec3f(length(out), clamp(along / half, -1.0, 1.0), out.x);
}

// `d` away from a coil that is `wide` to both sides; `turn` counts its windings.
fn wire(d: f32, t: f32, wide: f32, turn: f32) -> vec3f {
  let core = smoothstep(wide + 0.7, wide - 0.7, d);
  let round = sqrt(max(1.0 - pow(min(d / (wide + 0.7), 1.0), 2.0), 0.0));
  var c = lit(t) * core * (0.9 + 1.5 * round) * (0.86 + 0.14 * cos(TAU * turn));
  c += lit(0.78 * t) * 0.55 * exp(-d / 4.0);
  c += lit(0.62 * t) * 1.3 / (1.0 + d * d / 260.0);
  return c;
}

// A ray of the plate shows the point of the wire that it meets further out, and faintly the one across.
fn lamp(p: vec2f) -> vec3f {
  let alone = f.own[0].z == 0.0;
  let at = select(f.own[0].xy, 0.5 * f.size, alone);
  let r = select(f.own[0].z, 0.36 * f.size.y, alone);
  let t = 2700.0 + f.own[0].w;
  let q = p - at + 0.013;
  let rho = max(length(q), 0.01);
  let u = q / rho;
  let h = hexagon(q, r);
  // Hottest between the pegs that hold it.
  let wide = clamp(0.019 * r, 0.8, 1.9);
  var c = wire(h.x, t * (1.0 - 0.22 * pow(abs(h.y), 5.0)), wide, (0.5 * h.y * r + 0.7 * h.z) / 2.8);
  c += wire(max(sd_box(q, vec2f(0.3 * wide, 0.36 * r)), 0.0), f.own[1].x, wide, (q.y + 0.7 * q.x) / 2.8);

  let turn = fract(atan2(u.y, u.x) / (PI / 3.0) + 0.5) - 0.5;
  let reach = 0.8660254 * r / cos(turn * PI / 3.0);
  // The further out, the wider the light runs apart.
  let fan = 0.08 + 0.92 * pow(cos(turn * PI), 6.0 * clamp(1.6 * r / (rho + r), 0.35, 1.0));
  let far = 0.10 * exp(-max(rho - reach, 0.0) / (3.2 * r));
  let e = fan * (mirrored(rho - reach, 0.55 * r) + far + 0.25 * mirrored(rho + reach, 0.55 * r));
  let k = glow(f.own[1].x) * pow(abs(u.y), 14.0) * mirrored(max(rho - 0.4 * r, 0.0), 0.4 * r);
  c += metal((e * glow(t) * 0.55 + 0.35 * k) * groove(rho, 0.0) * rays(u, rho), t);

  // Under the hexagon, or as far below its middle as above it if the text is inside.
  let begins = f.own[1].y;
  let ends = select(1e4, 2.0 * at.y - begins, begins < at.y);
  let quiet = smoothstep(0.0, 40.0, p.y - begins) * smoothstep(0.0, 40.0, ends - p.y) * smoothstep(f.own[1].z + 90.0, f.own[1].z - 40.0, abs(q.x));
  return c * (1.0 - 0.85 * quiet);
}

// Behind a dialog, whose edge is the wire.
fn sheet(p: vec2f) -> vec3f {
  let half = f.own[2].zw;
  let q = p - f.own[2].xy + 0.013;
  let rho = max(length(q), 0.01);
  let u = q / rho;
  let out = half / max(abs(u), vec2f(1e-4));
  let reach = min(out.x, out.y);
  let along = select(u.x * reach / half.x, u.y * reach / half.y, out.x < out.y);
  let fan = 0.15 + 0.85 * pow(cos(along * PI / 2.0), 3.0);
  let t = f.own[3].x;
  let d = max(sd_box(q, half), 0.0);
  let e = 0.9 * fan * mirrored(rho - reach, 150.0) * glow(t);
  return metal(e * groove(rho, rho / length(f.size) * 2.0) * rays(u, rho), 2400.0) + lit(t) * 1.8 / (1.0 + d * d / 250.0);
}

// Everywhere else: the line under the title bar shines down while a program runs.
fn work(p: vec2f) -> vec3f {
  let top = f.own[3].w;
  let middle = vec2f(0.5, 1.9) * f.size;
  let q = p - middle;
  let rho = max(length(q), 0.01);
  let u = q / rho;
  let reach = (middle.y - top) / max(-u.y, 0.05);
  let g = groove(rho, (p.y - top) / f.size.y) * rays(u, rho);
  let near = mirrored(reach - rho, 0.22 * f.size.y);
  return metal(near * glow(f.own[1].w) * g, 2000.0) + vec3f(0.30, 0.42, 0.60) * 0.16 * f.own[3].y * g * near;
}

// Beside the bytes one sees half of the plate that the file was turned from, and the caret is the lamp in
// front of it: the light in the grooves points to where one is.
fn plate(p: vec2f) -> vec3f {
  let i = room_at(p);
  if i < 0 { return vec3f(0.0); }
  let r = f.rooms[i];
  let size = r.zw - r.xy;
  if size.x < 150.0 || size.y < 240.0 || size.y > 6.0 * size.x || f.caret.x < 0.0 { return vec3f(0.0); }
  let hub = vec2f(r.z, 0.5 * (r.y + r.w));
  let most = min(0.94 * size.x, 0.46 * size.y);
  let q = p - hub + 0.013;
  let rho = max(length(q), 0.01);
  let u = q / rho;
  let aim = abs(dot(u, normalize(f.caret - hub)));
  let rim = smoothstep(most + 0.8, most - 0.8, rho) * smoothstep(0.08 * most, 0.08 * most + 2.0, rho);
  let edge = exp(-pow((rho - most + 2.5) / 1.6, 2.0)) + exp(-pow((rho - 0.08 * most - 3.0) / 1.6, 2.0));
  let e = (0.035 + 0.16 * pow(aim, 40.0) + 0.05 * pow(aim, 6.0)) * (groove(rho, rho / most) * rays(u, rho) + 1.2 * edge) * rim;
  return mix(metal(e, 1900.0), vec3f(0.30, 0.42, 0.60) * e, f.own[3].y);
}

fn ambient(p: vec2f) -> vec4f {
  var c = vec3f(0.0);
  if f.over > 0.5 {
    if f.own[2].z > 0.0 { c = sheet(p); }
  } else if f.own[3].z < 0.5 {
    c = lamp(p);
  } else {
    c = work(p) + plate(p);
  }
  // What the pointer passes gets warm, and is mirrored along the ray it is on.
  let d = distance(p, f.pointer);
  c += lit(1200.0) * 1.6 * exp(-d * d / 3000.0);
  return vec4f(1.0 - exp(-1.3 * c), 0.0);
}

// What happened glows in the bytes, the lines and the wire, which draper.rs paints.
fn moment(p: vec2f) -> vec4f {
  return vec4f(0.0);
}
