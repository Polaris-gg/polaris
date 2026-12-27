// Winter (`winter.rs`): frost on a card's edges, falling flakes, and the snow that settled on a
// card. Colours are worked out in sRGB values, as the rest of the interface's are.

struct Sheet {
    // xy: what is painted, in px. z: physical pixels per px. w: 1 when the target stores linear light.
    view: vec4<f32>,
    // The card, from the painted area's top left: x, y, width, height.
    card: vec4<f32>,
    // Corner radius, seed, 1 on a dark theme, strength.
    look: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: Sheet;

fn clip(p: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(p.x / u.view.x * 2.0 - 1.0, 1.0 - p.y / u.view.y * 2.0, 0.0, 1.0);
}

// A straight sRGB colour and its alpha, as the target wants it (premultiplied).
fn out(rgb: vec3<f32>, a: f32) -> vec4<f32> {
    let c = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let lin = select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
    return vec4<f32>(select(c, lin, u.view.w > 0.5) * a, a);
}

// ------------------------------------------------------------------------------- noise

fn hash2(p: vec2<f32>) -> vec2<f32> {
    var q = fract(vec3<f32>(p.xyx) * vec3<f32>(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yzx + 33.33);
    return fract((q.xx + q.yz) * q.zy);
}

fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let s = f * f * (3.0 - 2.0 * f);
    let a = hash2(i).x;
    let b = hash2(i + vec2<f32>(1.0, 0.0)).x;
    let c = hash2(i + vec2<f32>(0.0, 1.0)).x;
    let d = hash2(i + vec2<f32>(1.0, 1.0)).x;
    return mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
}

fn clouds(p: vec2<f32>) -> f32 {
    return noise(p) * 0.55 + noise(p * 2.13 + 7.1) * 0.3 + noise(p * 4.31 + 3.7) * 0.15;
}

// Distance to the nearest line between two cells of a random mosaic: the facets of ice.
fn facets(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    var one = 8.0;
    var two = 8.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let g = vec2<f32>(f32(x), f32(y));
            let d = length(g + hash2(i + g) - f);
            if (d < one) { two = one; one = d; } else if (d < two) { two = d; }
        }
    }
    return two - one;
}

fn rounded(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// --------------------------------------------------------------------------------- ice

struct Ice {
    @builtin(position) at: vec4<f32>,
    // From the card's top left, in px.
    @location(0) p: vec2<f32>,
}

@vertex
fn vs_ice(@builtin(vertex_index) i: u32) -> Ice {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: Ice;
    o.at = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    o.p = uv * u.view.xy - u.card.xy;
    return o;
}

@fragment
fn fs_ice(v: Ice) -> @location(0) vec4<f32> {
    let size = u.card.zw;
    let r = min(u.look.x, min(size.x, size.y) * 0.5);
    let px = 1.0 / u.view.z;
    let sd = rounded(v.p - size * 0.5, size * 0.5, r);
    let inside = -sd;
    let cover = clamp(0.5 + inside / px, 0.0, 1.0);
    if (cover <= 0.0) { return vec4<f32>(0.0); }

    // How far the frost creeps in from a corner, and how much each corner has: the top right and
    // the bottom left ones the most, a little different on every card.
    let reach = clamp(min(size.x, size.y) * 0.62, 9.0, 86.0);
    let dice = vec4<f32>(hash2(vec2<f32>(u.look.y, 1.7)), hash2(vec2<f32>(u.look.y, 9.2)));
    let amount = vec4<f32>(0.35, 0.95, 0.8, 0.45) + (dice - 0.5) * 0.4;
    let q = size - v.p;
    // Wider than tall, as frost runs along a pane's edges.
    let k = vec2<f32>(0.62, 1.0);
    let far = vec4<f32>(length(v.p * k), length(vec2<f32>(q.x, v.p.y) * k), length(vec2<f32>(v.p.x, q.y) * k), length(q * k));
    let corner = dot(amount, exp(-far * far / (reach * reach * 0.42)));
    // Beyond the frost there is nothing but clear pane.
    if (corner < 0.004 && inside > 14.0) { return vec4<f32>(0.0); }

    let s = v.p + u.look.y * vec2<f32>(3.1, 1.3);
    let warp = vec2<f32>(noise(s * 0.11), noise(s * 0.11 + 31.0)) - 0.5;
    let cloud = clouds(s * 0.075 + warp);
    let grain = clouds(s * 0.42 + warp * 2.0);
    let needles = 1.0 - smoothstep(0.0, 0.16, facets(s * vec2<f32>(0.075, 0.1) + warp * 0.35));
    let fine = 1.0 - smoothstep(0.0, 0.22, facets(s * 0.23 + warp * 0.6));
    let speck = step(0.86, hash2(floor(s / 1.25)).x);

    let edge = exp(-inside / (1.6 + 5.0 * cloud * cloud));
    let frost = clamp(corner * (0.3 + 1.1 * cloud) + edge * 0.3, 0.0, 1.0);
    var a = frost * frost * (0.16 + 0.5 * grain);
    a += frost * (needles * 0.2 + fine * 0.13 * grain + speck * 0.2 * cloud);
    // Words, and grey icons, start some 12 px in: from there on it is only a breath on the glass.
    a = mix(min(a, 0.13), a, 1.0 - smoothstep(2.0, 11.0, inside));
    // The rim: a hairline that catches the light in places.
    let rim = 1.0 - smoothstep(0.6, 1.5, inside);
    let glint = smoothstep(0.32, 0.8, noise(vec2<f32>((v.p.x + v.p.y) * 0.016, u.look.y)));
    a += rim * (0.13 + 0.3 * glint + 0.35 * corner);
    a = clamp(a, 0.0, 0.8) * u.look.w * cover;

    let dark = u.look.z > 0.5;
    let deep = select(vec3<f32>(0.42, 0.66, 0.86), vec3<f32>(0.5, 0.7, 0.82), dark);
    let pale = select(vec3<f32>(0.6, 0.79, 0.93), vec3<f32>(0.89, 0.97, 1.0), dark);
    return out(mix(deep, pale, clamp(grain * 0.9 + needles * 0.5 + rim * 0.5, 0.0, 1.0)), a);
}

// ------------------------------------------------------------------------------ flakes

struct Flake {
    @builtin(position) at: vec4<f32>,
    @location(0) p: vec2<f32>,
    @location(1) @interpolate(flat) r: f32,
    @location(2) @interpolate(flat) a: f32,
}

@vertex
fn vs_flake(@builtin(vertex_index) i: u32, @location(0) f: vec4<f32>) -> Flake {
    let c = vec2<f32>(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
    var o: Flake;
    o.p = c * (f.z + 1.5);
    o.at = clip(f.xy + o.p);
    o.r = f.z;
    o.a = f.w;
    return o;
}

@fragment
fn fs_flake(v: Flake) -> @location(0) vec4<f32> {
    // Soft all the way through, like something slightly out of focus.
    let a = v.a * (1.0 - smoothstep(v.r * 0.35, v.r + 0.9, length(v.p)));
    let ink = select(vec3<f32>(0.55, 0.71, 0.88), vec3<f32>(0.92, 0.97, 1.0), u.look.z > 0.5);
    return out(ink, a);
}

// ------------------------------------------------------------------------ settled snow

struct Pile {
    @builtin(position) at: vec4<f32>,
    @location(0) p: vec2<f32>,
    // px under the snow's surface.
    @location(1) under: f32,
    // How deep the snow is here.
    @location(2) deep: f32,
}

@vertex
fn vs_pile(@location(0) f: vec4<f32>) -> Pile {
    var o: Pile;
    o.at = clip(f.xy);
    o.p = f.xy - u.card.xy;
    o.under = f.z;
    o.deep = f.w;
    return o;
}

@fragment
fn fs_pile(v: Pile) -> @location(0) vec4<f32> {
    let s = v.p + u.look.y * 5.3;
    // It hangs over the edge a little, unevenly.
    let lip = (0.4 + 2.8 * noise(vec2<f32>(s.x * 0.13, 2.0)) * noise(vec2<f32>(s.x * 0.041, 8.0)) * 1.6) * smoothstep(0.5, 3.0, v.deep);
    let low = v.under - v.deep;
    var a = clamp((v.under + 0.5) * u.view.z * 0.7, 0.0, 1.0) * clamp(0.5 + (lip - low), 0.0, 1.0);
    a *= smoothstep(0.15, 1.1, v.deep);
    let dark = u.look.z > 0.5;
    let top = vec3<f32>(0.95, 0.985, 1.0);
    let foot = select(vec3<f32>(0.6, 0.76, 0.91), vec3<f32>(0.6, 0.77, 0.86), dark);
    let depth = smoothstep(0.2, 1.0, v.under / max(v.deep + lip, 1.0));
    var ink = mix(top, foot, depth);
    ink += (noise(s * 0.8) - 0.5) * 0.09;
    ink += step(0.975, hash2(floor(s / 1.2)).y) * 0.2;
    // On a light page its outline is what shows.
    if (!dark) { ink = mix(vec3<f32>(0.63, 0.76, 0.9), ink, smoothstep(0.0, 1.6, v.under)); }
    return out(ink, a * 0.97);
}
