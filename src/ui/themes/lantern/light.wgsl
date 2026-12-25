// A lantern in front of a wall. The wall is the interface: one unit is one point on screen, y points
// down, z towards the viewer. The lantern is a drum around a vertical axis whose holes are the bits
// of the open file, with a small lamp inside. All light is worked out from there in one go: a place
// is lit if the straight line from the lamp to it goes through a hole.

struct Scene {
    size: vec4f,    // width, height, pixels per point, seconds the dust has moved
    cam: vec4f,     // eye x, y, distance, thickness of the air
    drum: vec4f,    // axis x, z, radius, turned by (holes)
    span: vec4f,    // top, bottom, height of the lamp, how open the holes are
    lamp: vec4f,    // colour, strength
    reel: vec4f,    // rows of the old file, of the new one, how far the new one has come, unused
    speed: vec4f,   // blurred around, blurred along, share of colour, reach of the light
    tone: vec4f,    // brightest wall without text, with text, strength of shadows, height of letters
    moth: vec4f,    // x, y, z, size
    wings: vec4f,   // heading, open, there, how solid it is itself
    blade: vec4f,   // y, strength, half height, unused
    pulse: vec4f,   // x, y, radius, strength
    tint: vec4f,    // colour of blade and pulse, strength of the searching beam
    beam: vec4f,    // where that points, number of boxes, their height, 1 if the drum is not seen from here
    mood: vec4f,    // how much has gone wrong, light without holes, blade from, to
    place: vec4f,   // upper left corner in pixels, how much of it is there, 1 for a target of linear light
    calm: vec4f,    // how far the light keeps away from what is written, and how bright it is there
    ground: vec4f,  // colour of the wall as it is written, strength of the light
    first: vec4f,   // one end of the accent, 1 for a palette of another theme
    second: vec4f,   // the other one, 1 for dark on light
    boxes: array<vec4f, 8>,
}
@group(0) @binding(0) var<uniform> u: Scene;
@group(0) @binding(1) var old_reel: texture_2d<f32>;
@group(0) @binding(2) var new_reel: texture_2d<f32>;
@group(0) @binding(3) var relief: texture_2d<f32>;
@group(0) @binding(4) var smooth_: sampler;

const TAU = 6.2831853;
const HOLES = 32.0;

@vertex
fn whole(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1), 0.0, 1.0);
}

fn grain(p: vec2f) -> f32 {
    return fract(52.9829189 * fract(0.06711056 * p.x + 0.00583715 * p.y));
}
fn lum(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

struct Hole { tint: vec3f, d: f32, open: f32, cell: vec2f, place: vec2f }

fn at_drum(theta: f32, y: f32) -> vec3f {
    let v = (y - u.span.x) / (u.span.y - u.span.x);
    return vec3f(u.drum.w - theta / TAU * HOLES, v, step(0.0, v) * step(v, 1.0));
}

fn cell(x: i32, row: i32, fresh: bool) -> vec4f {
    if fresh { return textureLoad(new_reel, vec2i(x, row), 0); }
    return textureLoad(old_reel, vec2i(x, row), 0);
}

/// What is at this place of the drum: the colour of the glass, the distance to the edge of the hole
/// in holes, and whether there is one.
fn hole(theta: f32, y: f32) -> Hole {
    let a = at_drum(theta, y);
    let fresh = a.y < u.reel.z;
    let rows = select(u.reel.x, u.reel.y, fresh);
    let row = a.y * rows;
    let x = i32(floor(a.x)) & 31;
    let t = cell(x, i32(clamp(floor(row), 0.0, rows - 1.0)), fresh);
    let place = vec2f(fract(a.x), fract(row)) - 0.5;
    let f = abs(place);
    let d = length(max(f - 0.17, vec2f(0.0))) - 0.2;
    return Hole(t.rgb, d, t.a * a.z, vec2f(f32(x), floor(row)), place);
}

/// Old glass is uneven, and no pane is like the next. `f` is the place in the hole, from -0.5 to 0.5.
fn uneven(c: vec2f, f: vec2f) -> f32 {
    let seed = fract(sin(dot(c, vec2f(12.98, 78.23))) * 437.58);
    let w = f * 7.0 + seed * 40.0;
    let ripple = sin(w.x * 1.3 + 1.9 * sin(w.y * 0.9 + seed * 9.0)) * sin(w.y * 1.7 + 1.3 * sin(w.x * 1.1));
    return (0.62 + 0.55 * seed) * (0.82 + 0.38 * ripple + 0.55 * exp(-dot(f, f) * 9.0));
}

/// Light that leaves the drum here, blurred where it turns quickly, so that nothing ever flickers.
fn through(theta: f32, y: f32, soft: f32) -> vec3f {
    let a = at_drum(theta, y);
    if a.z == 0.0 { return vec3f(0.0); }
    let fresh = a.y < u.reel.z;
    let rows = select(u.reel.x, u.reel.y, fresh);
    let row = a.y * rows;
    let r = i32(clamp(floor(row), 0.0, rows - 1.0));
    let t = cell(i32(floor(a.x)) & 31, r, fresh);
    let place = vec2f(fract(a.x), fract(row)) - 0.5;
    let f = abs(place);
    let d = length(max(f - 0.17, vec2f(0.0))) - 0.2;
    let x = i32(floor(a.x)) & 31;
    var c = vec3f(0.0);
    if t.a > 0.0 && d < soft {
        c = t.rgb * uneven(vec2f(f32(x), f32(r)), place) * (1.0 - smoothstep(-soft, soft, d));
    }
    c = mix(c, cell(32, r, fresh).rgb * 0.8, u.speed.x);
    if u.speed.y > 0.0 {
        // The lamp runs up or down inside: every column of holes becomes a streak.
        let next = i32(clamp(round(row), 0.0, rows - 1.0));
        let streak = mix(cell(34 + x, r, fresh).rgb, cell(34 + x, next, fresh).rgb, abs(place.y)) * (1.0 - smoothstep(0.37 - soft, 0.37 + soft, f.x));
        c = mix(c, mix(streak * 1.5, cell(33, r, fresh).rgb * 0.8, u.speed.x), u.speed.y);
    }
    return mix(c, u.lamp.rgb * lum(c) * 2.2, u.mood.x);
}

/// The light of the whole file around here, which does not change when the drum turns.
fn even(y: f32) -> vec3f {
    let v = clamp((y - u.span.x) / (u.span.y - u.span.x), 0.0, 1.0);
    let fresh = v < u.reel.z;
    let rows = select(u.reel.x, u.reel.y, fresh);
    let row = clamp(v * rows - 0.5, 0.0, rows - 1.0);
    return mix(cell(33, i32(row), fresh).rgb, cell(33, i32(min(row + 1.0, rows - 1.0)), fresh).rgb, fract(row));
}

/// In a palette of another theme light is told by its brightness and how warm it is, along the accent.
fn dyed(c: vec3f) -> vec3f {
    // On paper it keeps its colors, like sun behind stained glass: most accents there are only ink.
    if u.first.w < 0.5 || u.second.w > 0.5 { return c; }
    let warm = (c.r - c.b) / max(c.r + c.g + c.b, 1e-5);
    let hue = mix(u.second.rgb, u.first.rgb, smoothstep(-0.4, 0.6, warm));
    return min(hue * lum(c) / max(lum(hue), 0.02), vec3f(1.0));
}

fn direction(dx: f32, dz: f32) -> f32 {
    return atan2(dx, -dz);
}

fn fall(dist: f32) -> f32 {
    let k = dist / u.speed.w;
    return 1.0 / (1.0 + k * k);
}

fn oval(p: vec2f, at: vec2f, r: vec2f, a: f32) -> f32 {
    return (length(turned(p - at, a) / r) - 1.0) * min(r.x, r.y);
}
/// A luna moth: the front edge almost straight, the hind wings drawn out into tails.
fn fore(p: vec2f) -> f32 {
    return max(oval(p, vec2f(0.47, -0.17), vec2f(0.62, 0.32), -0.40), -oval(p, vec2f(0.98, 0.30), vec2f(0.42, 0.40), 0.3));
}
fn hind(p: vec2f) -> f32 {
    let wing = oval(p, vec2f(0.29, 0.24), vec2f(0.30, 0.34), 0.35);
    let t = clamp((p.y - 0.30) / 0.95, 0.0, 1.0);
    let tail = length(vec2f(p.x - 0.36 - 0.10 * sin(t * 3.6), p.y - 0.30 - 0.95 * t)) - mix(0.15, 0.055, smoothstep(0.0, 0.55, t)) - 0.035 * smoothstep(0.75, 1.0, t);
    let k = clamp(0.5 + (wing - tail) * 3.0, 0.0, 1.0);
    return mix(wing, tail, k) - k * (1.0 - k) / 6.0;
}
fn wings(q: vec2f, open: f32) -> f32 {
    let p = vec2f(abs(q.x) / open, q.y);
    return min(fore(p), hind(p)) * mix(0.5, 1.0, open);
}
fn trunk(q: vec2f) -> f32 {
    let y = clamp(q.y, -0.22, 0.30);
    let body = length(vec2f(q.x, q.y - y)) - 0.105 * (1.0 - 0.6 * smoothstep(-0.1, 0.32, y));
    // Feathered feelers, bent outwards.
    let x = abs(q.x);
    let up = clamp((-0.28 - q.y) / 0.34, 0.0, 1.0);
    let feeler = abs(x - 0.05 - 0.30 * sqrt(up)) - 0.05 * sin(up * 3.1416);
    return min(body, max(feeler, max(q.y + 0.28, -0.62 - q.y)));
}
/// Distance to a moth of about unit wingspan either side, head up. `open` folds the wings.
fn moth(q: vec2f, open: f32) -> f32 {
    return min(wings(q, open), trunk(q));
}

fn turned(p: vec2f, a: f32) -> vec2f {
    return vec2f(p.x * cos(a) + p.y * sin(a), -p.x * sin(a) + p.y * cos(a));
}

fn moth_shade(p: vec3f, lamp: vec3f) -> f32 {
    if u.wings.z <= 0.0 { return 1.0; }
    let m = u.moth.xyz - lamp;
    let k = dot(m, m) / dot(p - lamp, m);
    if k <= 0.0 || k >= 1.0 { return 1.0; }
    let n = normalize(m);
    let off = lamp + (p - lamp) * k - u.moth.xyz;
    let e1 = normalize(cross(vec3f(0.0, 1.0, 0.0), n));
    let e2 = cross(n, e1);
    let q = turned(vec2f(dot(off, e1), dot(off, e2)), u.wings.x) / u.moth.w;
    let soft = 0.05 + 0.12 * k;
    return 1.0 - u.wings.z * (1.0 - smoothstep(-soft, soft, moth(q, u.wings.y))) * 0.94;
}

/// Whether this belongs to a floating window.
fn boxed(p: vec2f) -> bool {
    for (var i = 0; i < i32(u.beam.y); i++) {
        if all(p > u.boxes[i].xy) && all(p < u.boxes[i].zw) { return true; }
    }
    return false;
}

fn box_shade(p: vec2f, lamp: vec3f) -> f32 {
    var s = 1.0;
    let up = u.beam.z / lamp.z;
    let q = p + (lamp.xy - p) * up;
    let soft = 5.0 + 0.035 * distance(lamp.xy, p);
    for (var i = 0; i < i32(u.beam.y); i++) {
        let b = u.boxes[i];
        let here = max(abs(p - (b.xy + b.zw) * 0.5) - (b.zw - b.xy) * 0.5, vec2f(0.0));
        if all(here <= vec2f(0.0)) { return 0.4; }
        let d = abs(q - (b.xy + b.zw) * 0.5) - (b.zw - b.xy) * 0.5 + 12.0;
        let sd = length(max(d, vec2f(0.0))) + min(max(d.x, d.y), 0.0) - 12.0;
        s *= smoothstep(-soft, soft, sd);
    }
    return s;
}

/// Shadow of the letters, which stand off the wall by `tone.w`. The step grows with the distance, and
/// what is looked at gets coarser with it, which is just how a shadow gets softer.
fn letter_shade(p: vec2f, lamp: vec3f, noise: f32) -> f32 {
    let way = (lamp.xy - p) * (u.tone.w / lamp.z);
    let far = length(way);
    let go = way / max(far, 0.001) * min(far, 64.0);
    var dark = 0.0;
    let n = 12.0;
    let coarse = max(log2(min(far, 64.0) / n * u.size.z), 0.0);
    for (var i = 0.0; i < n; i += 1.0) {
        let k = (i + 0.35 + noise * 0.6) / n;
        let c = textureSampleLevel(relief, smooth_, (p + go * k) / u.size.xy, coarse * (0.35 + k * 0.65)).r;
        dark = max(dark, min(c * (1.0 + coarse * 0.8), 1.0) * (1.0 - 0.75 * k * k));
    }
    return 1.0 - dark * u.tone.z;
}

/// How much there is to read around here, from four coarse views side by side, so that their squares
/// are not seen.
fn written(uv: vec2f) -> f32 {
    let d = 13.0 / vec2f(textureDimensions(relief));
    var sum = 0.0;
    for (var i = 0; i < 4; i++) {
        let at = uv + d * vec2f(f32(i & 1) * 2.0 - 1.0, f32(i >> 1u) * 2.0 - 1.0);
        sum += textureSampleLevel(relief, smooth_, at, 4.3).b + textureSampleLevel(relief, smooth_, uv + (at - uv) * 1.9, 5.3).b;
    }
    return sum / 8.0;
}

/// Whether there is anything to read within some forty points, or on most sides a little further away:
/// a gap between two columns belongs to the text, the empty half of a panel does not.
fn beside(uv: vec2f) -> f32 {
    if boxed(uv * u.size.xy) { return 1.0; }
    let size = u.size.z / vec2f(textureDimensions(relief));
    let blur = 4.7 + log2(u.size.z);
    var near = textureSampleLevel(relief, smooth_, uv, blur).b;
    var sides = 0.0;
    for (var i = 0; i < 8; i++) {
        let a = (f32(i) + 0.5) * TAU / 8.0;
        let d = size * vec2f(cos(a), sin(a));
        near += textureSampleLevel(relief, smooth_, uv + 30.0 * d, blur).b;
        sides += 1.0 - exp(-200.0 * textureSampleLevel(relief, smooth_, uv + 85.0 * d, blur + 1.0).b);
    }
    // It has to reach 1: the light is so strong that a thousandth of it can still be seen.
    return smoothstep(0.0, 0.92, max(1.0 - exp(-450.0 * near), smoothstep(3.6, 5.2, sides)));
}

@fragment
fn light(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let p = (pixel.xy - u.place.xy) / u.size.z;
    let uv = p / u.size.xy;
    let noise = grain(pixel.xy);
    let axis = u.drum.xy;
    let R = u.drum.z;
    let lamp = vec3f(axis.x, u.span.z, axis.y);
    let eye = vec3f(u.cam.xy, u.cam.z);
    let ray = vec3f(p, 0.0) - eye; // reaches the wall at 1

    let ground = textureSampleLevel(relief, smooth_, uv, 0.0).rg;
    // A letter covers the plate it stands on, whose light has to stay away from its edges too.
    // Under solid ink only the coarser view still knows it.
    let around = textureSampleLevel(relief, smooth_, uv, 1.5).rg;
    let veil = 1.0 - min(max(ground.g / max(1.0 - ground.r, 0.02), around.g / max(1.0 - around.r, 0.02)), 1.0);
    // How much is written around here.
    let text = 1.0 - exp(-230.0 * written(uv));
    let quiet = select(0.0, u.calm.x * beside(uv), u.calm.x > 0.0);

    // Where the line of sight meets the drum.
    let o = eye.xz - axis;
    let a = dot(ray.xz, ray.xz);
    let b = dot(o, ray.xz);
    let past = length(o - ray.xz * (b / a));
    let px = 1.0 / u.size.z;
    var solid = 0.0;
    var body = vec3f(0.0);
    var stop = 1.0;
    let cap = R * 0.16 + 2.0;
    if past < R && u.beam.w == 0.0 {
        let root = sqrt(R * R * a * 1.0 - (dot(o, o) * a - b * b)) / a;
        let near = -b / a - root;
        let hit = eye + ray * near;
        let back = eye + ray * (-b / a + root);
        let inside = min(hit.y - (u.span.x - cap), u.span.y + cap - hit.y);
        solid = clamp((R - past) / px, 0.0, 1.0) * clamp(inside / px + 0.5, 0.0, 1.0);
        if solid > 0.0 {
            stop = near;
            let n = (hit.xz - axis) / R;
            let h = hole(direction(n.x, n.y), hit.y);
            let hb = hole(direction((back.x - axis.x) / R, (back.z - axis.y) / R), back.y);
            let dy = (hit.y - lamp.y) / (R * 1.7);
            let warm = 1.0 / (1.0 + dy * dy);
            let detail = 1.0 / HOLES / (px / (R * TAU));
            let soft = clamp(0.5 / detail, 0.02, 0.4);
            let open = h.open * (1.0 - smoothstep(-soft, soft, h.d)) * u.span.w;
            // The metal is thick: what can be seen of the side of a hole is lit from inside.
            let deep = eye + ray * (near + 0.09 * R / length(ray) / max(n.y, 0.25));
            let hd = hole(direction(deep.x - axis.x, deep.z - axis.y), deep.y);
            let side = open * smoothstep(-soft, soft, hd.d) * smoothstep(40.0, 80.0, R);
            let far_open = hb.open * (1.0 - smoothstep(-0.04, 0.04, hb.d));
            // Seen through a hole: the lit inside, the holes on the other side, and the lamp.
            let miss = length(cross(lamp - eye, normalize(ray)));
            let q = miss / R;
            let core = exp(-q * q * 26.0);
            let halo = 1.0 / (1.0 + q * q * 14.0);
            let face = clamp(n.y, 0.0, 1.0);
            let pane = uneven(h.cell, h.place);
            var glass = h.tint * (0.13 + 0.75 * warm * pane) * (0.3 + 0.7 * face) * mix(1.0, 0.55, far_open);
            glass += (h.tint * 0.9 + u.lamp.rgb * 0.25) * halo * 1.1 + vec3f(1.0, 0.9, 0.72) * core * 1.6;
            let rim = (1.0 - smoothstep(0.0, 0.07, h.d)) * h.open;
            // Dark brass: hardly any light of its own, a cool line from a window somewhere, warm edges.
            let edge = (1.0 - face) * (1.0 - face) * (1.0 - face);
            let line = (n.x + 0.58) / 0.07;
            let brush = 0.8 + 0.2 * sin(hit.y * 3.1) * sin(hit.y * 1.27);
            var metal = u.lamp.rgb * (0.0012 + 0.03 * warm * edge) * brush;
            metal += vec3f(0.30, 0.42, 0.75) * 0.016 * exp(-line * line) * brush;
            // Bright panes spill over onto the metal around them.
            if R > 40.0 {
                let g = at_drum(direction(n.x, n.y), hit.y);
                let fresh = g.y < u.reel.z;
                let rows = select(u.reel.x, u.reel.y, fresh);
                let at = vec2f(g.x, g.y * rows);
                let home = floor(at);
                let unit = vec2f(R * TAU / HOLES, (u.span.y - u.span.x) / rows) / 30.0;
                var spill = vec3f(0.0);
                for (var i = 0; i < 25; i++) {
                    let c = home + vec2f(f32(i % 5) - 2.0, f32(i / 5) - 2.0);
                    if c.y < 0.0 || c.y >= rows { continue; }
                    let off = (at - c - 0.5) * unit;
                    spill += cell(i32(c.x) & 31, i32(c.y), fresh).rgb * exp(-dot(off, off) * 2.6);
                }
                metal += spill * (0.006 + 0.055 * warm) * (0.35 + 0.65 * face) * brush;
            }
            metal += (h.tint * 0.7 + u.lamp.rgb * 0.3) * rim * (0.03 + 0.45 * warm) * (0.4 + 0.6 * face);
            glass = mix(glass, (h.tint * 0.5 + u.lamp.rgb * 0.5) * (0.05 + 0.5 * warm), side);
            let v = (hit.y - u.span.x) / (u.span.y - u.span.x);
            let ends = step(v, 0.0) + step(1.0, v);
            let shine = (n.x - 0.32) / 0.2;
            let groove = smoothstep(0.0, 1.5, min(abs(hit.y - u.span.x), abs(hit.y - u.span.y)));
            metal += vec3f(1.0, 0.62, 0.30) * ends * groove * (0.010 + 0.10 * exp(-shine * shine) + 0.05 * exp(-line * line));
            // Two bright hoops hold what is on screen.
            let hoop = min(abs(hit.y - u.reel.w), abs(hit.y - u.blade.w));
            let held = (1.0 - smoothstep(0.6, 0.6 + 1.5 * px, hoop)) * step(0.001, u.blade.w);
            body = mix(metal, glass * u.lamp.w, open * (1.0 - ends));
            body = mix(body, vec3f(1.0, 0.72, 0.38) * (0.25 + 0.75 * face), held);
            // Bright glass goes towards white last, and never loses its colour before that.
            let peak = max(body.r, max(body.g, body.b));
            body = mix(body / max(peak, 1.0), vec3f(1.0, 0.95, 0.86), smoothstep(1.2, 3.4, peak) * 0.85);
        }
    }

    // The wall, if it can be seen.
    var c = vec3f(0.0);
    var shade = 1.0;
    var glow = vec3f(0.0);
    if solid < 1.0 {
        let to = vec2f(p.x - axis.x, -axis.y);
        let r = length(to);
        let dist = length(vec3f(to.x, p.y - lamp.y, axis.y));
        let theta = direction(to.x, to.y);
        let y = lamp.y + (p.y - lamp.y) * R / r;
        let reach = fall(dist) * sqrt(axis.y / dist);
        var e = through(theta, y, 0.11) * (1.0 - quiet) * reach;
        // While it keeps to itself a dim glow is behind everything, the same wherever the drum has turned.
        glow = dyed((even(y) + u.lamp.rgb * 0.05) * reach * u.lamp.w) * u.calm.x;
        // The slit that shows where the program stands.
        let off = (p.y - u.blade.x) / u.blade.z;
        let along = smoothstep(u.mood.z - 40.0, u.mood.z, p.x) * (1.0 - smoothstep(u.mood.w, u.mood.w + 40.0, p.x));
        e += u.tint.rgb * u.blade.y * exp(-off * off) * along;
        // Some of it goes through the shade as a whole.
        let pool = dist / 330.0;
        e += u.lamp.rgb * u.mood.y / (1.0 + pool * pool * pool * pool);
        // The beam that goes round while something is being looked for.
        let turn = (fract((theta - u.beam.x) / TAU + 0.5) - 0.5) * TAU;
        e += u.lamp.rgb * u.tint.w * exp(-turn * turn * 60.0) * sqrt(reach) * (1.0 - quiet);
        let ring = (distance(p, u.pulse.xy) - u.pulse.z) / (14.0 + u.pulse.z * 0.12);
        e += u.tint.rgb * u.pulse.w * exp(-ring * ring) * (1.0 - quiet);
        shade = box_shade(p, lamp);
        if shade > 0.0 {
            shade *= letter_shade(p, lamp, noise) * mix(moth_shade(vec3f(p, 0.0), lamp), 1.0, quiet);
        }
        // The metal of the drum is lit from the wall too: a trace of light everywhere, so shadows are not holes.
        c = (e + u.lamp.rgb * 0.003 * reach) * u.lamp.w;
        // Letters keep their own colour, only the edge towards the lamp catches some of it.
        let up = normalize(lamp.xy - p + vec2f(0.001)) * 1.1;
        let edge = clamp(ground.r - textureSampleLevel(relief, smooth_, (p + up) / u.size.xy, 0.0).r, 0.0, 1.0);
        c = c * (1.0 - ground.r * 0.92) + e * u.lamp.w * edge * 0.6;
    }

    // The air between the wall and the eye.
    var air = vec3f(0.0);
    let steps = 14.0;
    let first = select(0.0, 1.0, solid > 0.5);
    // On the start screen mist hangs at the height of the lamp, where the rays run along the wall and
    // can be told apart.
    let mist = smoothstep(50.0, 90.0, R);
    let top = axis.y * mix(2.1, 1.5, mist);
    let from_z = mix(axis.y * 0.5 * mist, max(eye.z + ray.z * stop, 0.0), first);
    for (var i = 0.0; i < steps; i += 1.0) {
        let z = mix(from_z, top, (i + noise) / steps);
        let x = eye + ray * ((eye.z - z) / eye.z);
        let to = x.xz - axis;
        let r = length(to);
        if r > R {
            let dist = length(x - lamp);
            let y = lamp.y + (x.y - lamp.y) * R / r;
            let theta = direction(to.x, to.y);
            let turn = (fract((theta - u.beam.x) / TAU + 0.5) - 0.5) * TAU;
            let l = through(theta, y, 0.16) + u.lamp.rgb * u.tint.w * exp(-turn * turn * 60.0);
            air += l * fall(dist) * (R * 3.0 / (R * 3.0 + dist));
        }
    }
    air *= (1.0 - quiet) * u.cam.w * u.lamp.w * (top - from_z) / (top * steps);
    // The glow around the lamp itself.
    let k = eye.z / (eye.z - lamp.z);
    let q = distance(p, eye.xy + (lamp.xy - eye.xy) * k) / (R * k);
    air += u.lamp.rgb * u.lamp.w * (0.022 / (1.0 + q * q * 1.2)) * (1.0 - solid);
    c = c * (1.0 - solid);
    // Dust in the room, seen only where a bit lets light through.
    if R > 60.0 {
        for (var i = 0.0; i < 3.0; i += 1.0) {
            let z = axis.y * (0.45 + 0.55 * i);
            let x = eye.xy + ray.xy * ((eye.z - z) / eye.z);
            let home = floor(x / 64.0);
            let seed = fract(sin(vec3f(dot(home, vec2f(12.98, 78.23)), dot(home, vec2f(39.34, 11.13)), dot(home, vec2f(73.15, 52.23))) + i * 3.7) * 437.58);
            let mote = (home + 0.2 + 0.6 * seed.xy) * 64.0 + 11.0 * sin(u.size.w * (0.25 + 0.3 * seed.yz) + seed.zx * TAU);
            let near = distance(x, mote) / (0.7 + 0.9 * seed.z);
            let to = vec3f(mote, z) - lamp;
            let r = length(to.xz);
            if near < 3.0 && r > R && (eye.z - z) / eye.z < stop {
                air += through(direction(to.x, to.z), lamp.y + to.y * R / r, 0.2) * exp(-near * near) * fall(length(to)) * 0.55 * u.lamp.w;
            }
        }
    }
    air = air * (1.0 - ground.r * 0.9 * (1.0 - solid));

    // On the start screen it hangs from a chain.
    let hung = smoothstep(50.0, 90.0, R);
    let at_axis = p.x - (eye.x + (axis.x - eye.x) * eye.z / (eye.z - axis.y));
    let hook = eye.y + (u.span.x - cap - eye.y) * eye.z / (eye.z - axis.y);
    var iron = 0.0;
    if hung > 0.0 && p.y < hook + 1.0 && p.y > 42.0 && abs(at_axis) < 12.0 {
        let link = fract(p.y / 22.0) - 0.5;
        let flat_ = abs(length(max(abs(vec2f(at_axis, link * 22.0)) - vec2f(0.0, 5.5), vec2f(0.0))) - 4.6) - 1.1;
        let side = fract(p.y / 22.0 + 0.5) - 0.5;
        let thin = length(max(abs(vec2f(at_axis, side * 22.0)) - vec2f(0.0, 7.0), vec2f(0.0))) - 1.3;
        iron = (1.0 - smoothstep(-0.5 * px, px, min(flat_, thin))) * hung;
        let shine_ = exp(-(at_axis + 3.0) * (at_axis + 3.0) * 0.3);
        body = mix(body, vec3f(0.10, 0.062, 0.03) * (0.3 + 1.6 * shine_), iron);
    }

    c = dyed(c);
    air = dyed(air);
    body = dyed(body);
    // Never brighter than what can be read in front of it.
    // It is dimmest right around each letter, and a little brighter between them.
    let close = 1.0 - exp(-70.0 * max(textureSampleLevel(relief, smooth_, uv, 2.0).b, textureSampleLevel(relief, smooth_, uv, 3.0).b));
    let most = u.tone.x * pow(u.tone.y / u.tone.x, max(text, close)) * mix(1.5, 1.0, max(close, 1.0 - text)) * (1.0 - 0.6 * u.mood.x);
    let l = lum(c + air);
    // The shadows come after that, or strong light would wash them out.
    let level = 1.0 - exp(-l / most);
    c = (c * shade + air) * most * level / max(l, 1e-6);
    let dim = max(u.calm.y, 0.004);
    let g = lum(glow);
    c = (c + glow * shade * dim * (1.0 - exp(-g / dim)) / max(g, 1e-6)) * u.ground.w;
    // The line the program stands on has a plate of its own, on which light would be too much.
    let line = (1.0 - smoothstep(10.0, 13.0, abs(p.y - u.blade.x))) * step(u.mood.z, p.x) * step(p.x, u.mood.w);
    c *= 1.0 - 0.65 * line * min(u.blade.y / 0.2, 1.0);
    // On paper it does not get brighter: the light stains it, like sun behind coloured glass.
    let peak = max(c.r, max(c.g, c.b));
    var stain = vec4f(0.0);
    if u.second.w > 0.5 {
        let much = min(peak / most, 1.0) * mix(0.62, 0.075, max(text, close)) * veil;
        stain = vec4f(u.ground.rgb * mix(vec3f(1.0), c / max(peak, 1e-5), 0.8) * much, much);
        c = vec3f(0.0);
    }
    c = c * veil * (1.0 - iron) + body * max(solid, iron) * veil;

    // The moth itself, dark against the light, with a lit edge.
    var cover = max(solid, iron) * veil;
    if u.wings.w > 0.0 {
        let s = eye.z / (eye.z - u.moth.z);
        let q = turned(p - (eye.xy + (u.moth.xy - eye.xy) * s), u.wings.x) / (u.moth.w * s);
        let d = moth(q, u.wings.y);
        let w = 0.7 * px / (u.moth.w * s);
        let there = (1.0 - smoothstep(-w, w, d)) * u.wings.w;
        // Light comes through the wings: pale silk with veins, more of it on the side of the lamp, a
        // dark front edge that runs over the body, and one small window in every wing.
        let g = vec2f(abs(q.x) / u.wings.y, q.y);
        let toward = turned(normalize(lamp.xy - u.moth.xy + vec2f(0.01, 0.0)), u.wings.x);
        let side = 0.72 + 0.28 * dot(normalize(q + vec2f(0.001, 0.0)), toward);
        let vein = abs(fract(atan2(g.x + 0.05, g.y + 0.12) * 3.2) - 0.5);
        var lit = mix(vec3f(0.30, 0.20, 0.09), vec3f(0.98, 0.80, 0.46), side * (0.72 + 0.28 * smoothstep(0.0, 0.7, length(g)))) * mix(1.0, 0.72, smoothstep(0.40, 0.48, vein));
        lit *= mix(1.0, 0.66, step(hind(g), 0.0) * step(0.0, fore(g)));
        let window = min(length((g - vec2f(0.52, -0.20)) * vec2f(1.0, 1.35)), length(g - vec2f(0.32, 0.26)));
        lit = mix(lit, vec3f(0.20, 0.07, 0.03), 1.0 - smoothstep(0.075, 0.075 + 2.0 * w, window));
        lit = mix(lit, vec3f(1.0, 0.93, 0.74), 1.0 - smoothstep(0.035, 0.035 + 2.0 * w, window));
        let front = fore(g - vec2f(0.0, 0.085));
        lit = mix(lit, vec3f(0.24, 0.06, 0.07), smoothstep(-w, w, front) * step(g.y, 0.05 - g.x * 0.2) * step(fore(g), w));
        lit = mix(lit, vec3f(0.92, 0.80, 0.62) * (0.45 + 0.55 * side), 1.0 - smoothstep(-w, w, trunk(q)));
        lit = mix(lit, u.lamp.rgb * lum(lit) * 2.5, u.mood.x * 0.7);
        c = mix(c, dyed(lit), there);
        stain *= 1.0 - there;
        cover = max(cover, there);
    }
    stain *= 1.0 - max(solid, iron);
    var shown = pow(max(c, vec3f(0.0)), vec3f(1.0 / 2.2)) + stain.rgb;
    shown += (noise - 0.5) / 255.0 * step(0.002, lum(c));
    if u.place.w > 0.5 { shown = pow(max(shown, vec3f(0.0)), vec3f(2.2)); }
    return vec4f(shown, max(cover, stain.a)) * u.place.z;
}

// What stands off the wall: letters in red, those of them that somebody reads in blue. What hides the
// wall from the light in green.

struct Raised {
    @builtin(position) at: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) what: vec4f,
}
@group(1) @binding(0) var letters: texture_2d<f32>;

@vertex
fn raise(@location(0) p: vec2f, @location(1) uv: vec2f, @location(2) what: vec4f) -> Raised {
    let n = p / u.size.xy * 2.0 - 1.0;
    return Raised(vec4f(n.x, -n.y, 0.0, 1.0), uv, what);
}
/// `uv` below 0 is a plain area.
@fragment
fn raised(v: Raised) -> @location(0) vec4f {
    let ink = textureSampleLevel(letters, smooth_, v.uv / vec2f(textureDimensions(letters)), 0.0).a;
    return vec4f(v.what.xyz, v.what.w * select(ink, 1.0, v.uv.x < 0.0));
}

// Halves the size, for the coarser views of it.
@group(0) @binding(5) var finer: texture_2d<f32>;
@fragment
fn halve(@builtin(position) at: vec4f) -> @location(0) vec4f {
    // By the size of this one, for half of an odd size is rounded down.
    return textureSampleLevel(finer, smooth_, at.xy / vec2f(max(textureDimensions(finer) / 2u, vec2u(1u))), 0.0);
}
