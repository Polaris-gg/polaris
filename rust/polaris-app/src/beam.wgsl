// The composer's beam: the looks of the `border-beam` library (see
// assets/border-beam-NOTICE.md) as one fragment shader. `beam.rs` works out the numbers for a
// frame; this lays the library's three layers (the border line, the glow inside it and the
// bloom) over each other the way CSS does, in the colours' own (sRGB) values.
//
// The bloom is not a haze. CSS filters an element before it masks it, so the library's
// `blur(8px)` softens the bloom's colours and its 1 px mask then cuts a crisp line out of
// them: a second, softer light on the border, at about half strength because half of the
// blur reaches outside the card, where there is nothing.

struct Blob {
    // xy: centre in px from the card's top left. zw: radii in px.
    at: vec4<f32>,
    // Straight colour, and the alpha at the centre.
    ink: vec4<f32>,
}

struct Beam {
    // xy: the card in px. z: its corner radius. w: physical pixels per px.
    card: vec4<f32>,
    // x: shape (0 ring, 1 breath, 2 line, 3 flash). y: where the light is, in turns.
    // z: 1 on a dark theme. w: 1 when the target stores linear light (an sRGB format).
    kind: vec4<f32>,
    // How much of the line, the inner glow and the bloom shows. w: the soft inner edge's alpha.
    show: vec4<f32>,
    // Brightness and saturation of the line and inner glow, then of the bloom.
    filters: vec4<f32>,
    // Breath: the corner accents (top left, top right, bottom left, bottom right).
    corners: vec4<f32>,
    // Line: x where the glow is along the bottom edge in px, y its width and z its height (times).
    spot: vec4<f32>,
    // Flash: straight colour and alpha.
    flash: vec4<f32>,
    ring: array<Blob, 9>,
    glow: array<Blob, 9>,
    bloom: array<Blob, 9>,
}

@group(0) @binding(0) var<uniform> u: Beam;

struct Out {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle over the whole viewport, which iced sets to the card.
@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    var out: Out;
    out.at = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

const TAU: f32 = 6.2831853;
// The bloom's `blur(8px)`.
const BLUR: f32 = 8.0;

// Distance to a rounded rectangle's edge, negative inside.
fn rounded(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// How much of a pixel is inside an edge `sd` px away.
fn cover(sd: f32, px: f32) -> f32 {
    return clamp(0.5 - sd / px, 0.0, 1.0);
}

// Distance to a rounded rectangle as the Electron app's rasteriser draws one: it flattens each
// corner's quarter turn into 8 lines (16 once the radius passes about 48 physical pixels), so
// the edge runs along chords, up to a tenth of a pixel inside the arc. Measured on the real
// composer; it matters because the library stacks several such clips, and each one takes its
// share of an edge pixel again.
fn chords(p: vec2<f32>, half: vec2<f32>, r: f32, px: f32) -> f32 {
    let q = abs(p) - half + vec2<f32>(r);
    if (q.x <= 0.0 || q.y <= 0.0 || r <= 0.0) { return max(q.x, q.y) - r; }
    let step = TAU / 4.0 / select(8.0, 16.0, r > 48.0 * px);
    let a = (floor(atan2(q.y, q.x) / step) + 0.5) * step;
    return dot(q, vec2<f32>(cos(a), sin(a))) - r * cos(step * 0.5);
}

// The way in from a rounded rectangle's nearest edge.
fn inward(p: vec2<f32>, half: vec2<f32>, r: f32) -> vec2<f32> {
    let q = abs(p) - half + vec2<f32>(r);
    let s = vec2<f32>(select(1.0, -1.0, p.x < 0.0), select(1.0, -1.0, p.y < 0.0));
    if (q.x > 0.0 && q.y > 0.0) { return -normalize(q) * s; }
    if (q.x > q.y) { return vec2<f32>(-s.x, 0.0); }
    return vec2<f32>(0.0, -s.y);
}

fn ramp(x: f32, a: f32, b: f32, va: f32, vb: f32) -> f32 {
    return mix(va, vb, clamp((x - a) / (b - a), 0.0, 1.0));
}

// The window the turning light shows through (the library's conic mask).
fn window(x: f32) -> f32 {
    if (x < 0.30 || x > 0.95) { return 0.0; }
    if (x < 0.36) { return ramp(x, 0.30, 0.36, 0.0, 0.1); }
    if (x < 0.44) { return ramp(x, 0.36, 0.44, 0.1, 0.35); }
    if (x < 0.52) { return ramp(x, 0.44, 0.52, 0.35, 1.0); }
    if (x < 0.80) { return 1.0; }
    if (x < 0.86) { return ramp(x, 0.80, 0.86, 1.0, 0.35); }
    if (x < 0.92) { return ramp(x, 0.86, 0.92, 0.35, 0.1); }
    return ramp(x, 0.92, 0.95, 0.1, 0.0);
}

// The highlight in the light's lead: stops every 3 % to either side of 66 %.
fn highlight(x: f32, a: vec4<f32>) -> f32 {
    let d = abs(x - 0.66) / 0.03;
    if (d >= 4.0) { return 0.0; }
    if (d >= 3.0) { return mix(a.x, 0.0, d - 3.0); }
    if (d >= 2.0) { return mix(a.y, a.x, d - 2.0); }
    if (d >= 1.0) { return mix(a.z, a.y, d - 1.0); }
    return mix(a.w, a.z, d);
}

// The share of a normal distribution below `z`.
fn below(z: f32) -> f32 {
    return 0.5 * erfc(-z * 0.70710678);
}

// A ramp that leaves 0 at 0, blurred by 1.
fn soft_ramp(z: f32) -> f32 {
    return z * below(z) + 0.39894228 * exp(-0.5 * z * z);
}

// The narrow peak the bloom is made from, blurred by `s` turns: each stop bends the line, and
// a blurred bend is a soft ramp.
fn bloom_peak(x: f32, a: vec4<f32>, top: f32, s: f32) -> f32 {
    var at = array<f32, 12>(0.58, 0.62, 0.65, 0.67, 0.69, 0.70, 0.705, 0.715, 0.73, 0.75, 0.78, 0.82);
    var is = array<f32, 12>(0.0, a.x, a.y, a.z, a.w, top, top, a.w, a.z, a.y, a.x, 0.0);
    var sum = 0.0;
    var before = 0.0;
    for (var i = 0; i < 12; i++) {
        var slope = 0.0;
        if (i < 11) { slope = (is[i + 1] - is[i]) / (at[i + 1] - at[i]); }
        sum += (slope - before) * s * soft_ramp((x - at[i]) / s);
        before = slope;
    }
    return max(sum, 0.0);
}

// `top` painted over `under`, both premultiplied.
fn over(top: vec4<f32>, under: vec4<f32>) -> vec4<f32> {
    return top + under * (1.0 - top.a);
}

// `radial-gradient(ellipse rx ry at x y, colour, transparent)`, premultiplied.
fn spot(b: Blob, p: vec2<f32>) -> vec4<f32> {
    let d = length((p - b.at.xy) / max(b.at.zw, vec2<f32>(0.001)));
    let a = clamp(1.0 - d, 0.0, 1.0) * b.ink.a;
    return vec4<f32>(b.ink.rgb * a, a);
}

// A CSS background list: the first is on top.
fn ring_blobs(p: vec2<f32>) -> vec4<f32> {
    var c = vec4<f32>(0.0);
    for (var i = 8; i >= 0; i--) { c = over(spot(u.ring[i], p), c); }
    return c;
}

fn glow_blobs(p: vec2<f32>) -> vec4<f32> {
    var c = vec4<f32>(0.0);
    for (var i = 8; i >= 0; i--) { c = over(spot(u.glow[i], p), c); }
    return c;
}

fn bloom_blobs(p: vec2<f32>) -> vec4<f32> {
    var c = vec4<f32>(0.0);
    for (var i = 8; i >= 0; i--) { c = over(spot(u.bloom[i], p), c); }
    return c;
}

// The complementary error function, to a few thousandths (Abramowitz and Stegun 7.1.26).
fn erfc(x: f32) -> f32 {
    let z = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * z);
    let y = t * (0.254829592 + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429)))) * exp(-z * z);
    return select(2.0 - y, y, x >= 0.0);
}

// `box-shadow: inset 0 0 9px 1px`: how much of it reaches `depth` px in from the edge.
fn inner_edge(depth: f32) -> f32 {
    return 0.5 * erfc((depth - 1.0) / 6.364);
}

// The inner glow's mask: 28 px fades in from the top and bottom, joined with the same from
// the sides.
fn edges(p: vec2<f32>, size: vec2<f32>) -> f32 {
    let v = max(max(1.0 - p.y / 28.0, 1.0 - (size.y - p.y) / 28.0), 0.0);
    let h = max(max(1.0 - p.x / 28.0, 1.0 - (size.x - p.x) / 28.0), 0.0);
    return v + h - v * h;
}

// One corner accent of the breathing look: 60 px, gone at 70 % of the way out.
fn accent(p: vec2<f32>, corner: vec2<f32>, a: f32) -> f32 {
    return a * clamp(1.0 - length(p - corner) / 42.0, 0.0, 1.0);
}

// CSS `brightness()` then `saturate()`, on a premultiplied colour.
fn filtered(c: vec4<f32>, f: vec2<f32>) -> vec4<f32> {
    if (c.a <= 0.0 || (f.x == 1.0 && f.y == 1.0)) { return c; }
    var rgb = clamp(c.rgb / c.a * f.x, vec3<f32>(0.0), vec3<f32>(1.0));
    let s = f.y;
    let m = mat3x3<f32>(
        vec3<f32>(0.213 + 0.787 * s, 0.213 - 0.213 * s, 0.213 - 0.213 * s),
        vec3<f32>(0.715 - 0.715 * s, 0.715 + 0.285 * s, 0.715 - 0.715 * s),
        vec3<f32>(0.072 - 0.072 * s, 0.072 - 0.072 * s, 0.072 + 0.928 * s),
    );
    rgb = clamp(m * rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(rgb * c.a, c.a);
}

fn to_linear(c: vec4<f32>) -> vec4<f32> {
    if (c.a <= 0.0) { return c; }
    let s = c.rgb / c.a;
    let low = s / 12.92;
    let high = pow((s + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(high, low, s <= vec3<f32>(0.04045)) * c.a, c.a);
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let size = u.card.xy;
    let p = in.uv * size;
    let half = size * 0.5;
    let c = p - half;
    let r = min(u.card.z, min(half.x, half.y));
    let sd = rounded(c, half, r);
    // One physical pixel, in px: edges are a pixel soft.
    let px = 1.0 / u.card.w;
    // One clip by the card's shape. Every layer has two of them, one after the other (its own
    // `clip-path` and the `overflow: hidden` of the element that holds it).
    let cut = cover(chords(c, half, r, px), px);
    if (cut <= 0.0) { discard; }
    let depth = -sd;
    let shape = i32(u.kind.x + 0.5);
    // The 1 px border: a mask of the layer's rounded box without its content box. The ring and
    // the line round theirs a px tighter than the card that clips them, so it thins in the
    // corners; the breathing look's follows the card.
    let rim = max(r - select(0.0, 1.0, shape == 0 || shape == 2), 0.0);
    let edge = cover(chords(c, half, rim, px), px);
    let hole = cover(chords(c, half - vec2<f32>(1.0), max(rim - 1.0, 0.0), px), px);
    let band = (edge * (1.0 - hole) + hole * (1.0 - edge)) * cut * cut;
    // The line's own background is clipped to its rounded box before the mask is.
    let line1 = edge * band;
    // The inner glow: its background's rounded box, its mask's, and the two clips.
    let inside = cut * cut * cut * cut;
    // Where the bloom's blur reaches from this pixel: three depths in from the edge and three
    // places along it, each an equal share of the inner half of a Gaussian (what falls outside
    // the card finds nothing).
    let n = inward(c, half, r);
    let along = vec2<f32>(-n.y, n.x);
    var deep = array<f32, 3>(0.2120, 0.6824, 1.4992);
    var side = array<vec2<f32>, 3>(vec2<f32>(0.0, 0.11667), vec2<f32>(1.7321, 0.029167), vec2<f32>(-1.7321, 0.029167));
    let dark = u.kind.z > 0.5;
    // Highlights are white on a dark theme and black on a light one.
    let tint = select(vec3<f32>(0.0), vec3<f32>(1.0), dark);

    var line = vec4<f32>(0.0);
    var glow = vec4<f32>(0.0);
    var bloom = vec4<f32>(0.0);

    if (shape == 0) {
        // Ring: everything shows through a window that turns about the card's centre.
        let turn = fract(atan2(c.x, -c.y) / TAU - u.kind.y);
        let w = window(turn);
        let hl = highlight(turn, select(vec4<f32>(0.08, 0.2, 0.4, 0.55), vec4<f32>(0.1, 0.3, 0.6, 0.75), dark));
        line = over(vec4<f32>(tint * hl, hl), ring_blobs(p)) * (w * line1);
        let sh = u.show.w * inner_edge(depth);
        glow = over(vec4<f32>(tint * sh, sh), glow_blobs(p)) * (w * edges(p, size) * inside);
        if (band > 0.0 && u.show.z > 0.0) {
            var reach = 0.0;
            for (var k = 0; k < 3; k++) {
                for (var j = 0; j < 3; j++) {
                    reach += side[j].y * cover(rounded(c + n * (deep[k] * BLUR) + along * (side[j].x * BLUR), half, rim), px);
                }
            }
            // The peak turns with the light, so the blur spreads it along the line: by more
            // turns the nearer the centre.
            let q = c + n * (0.798 * BLUR);
            let s = BLUR / (TAU * max(length(q), 1.0));
            let bp = reach * bloom_peak(fract(atan2(q.x, -q.y) / TAU - u.kind.y), select(vec4<f32>(0.02, 0.08, 0.2, 0.4), vec4<f32>(0.03, 0.08, 0.2, 0.45), dark), select(0.6, 0.85, dark), s);
            bloom = vec4<f32>(tint * bp, bp) * band;
        }
    } else if (shape == 1) {
        // Breath: the blobs themselves swell, slide and dim; nothing turns.
        line = ring_blobs(p) * line1;
        let a = accent(p, vec2<f32>(0.0, 0.0), u.corners.x) + accent(p, vec2<f32>(size.x, 0.0), u.corners.y)
            + accent(p, vec2<f32>(0.0, size.y), u.corners.z) + accent(p, size, u.corners.w);
        glow = over(glow_blobs(p), vec4<f32>(tint * a, a)) * (edges(p, size) * inside);
        if (band > 0.0 && u.show.z > 0.0) {
            for (var k = 0; k < 3; k++) {
                for (var j = 0; j < 3; j++) {
                    let q = c + n * (deep[k] * BLUR) + along * (side[j].x * BLUR);
                    bloom += bloom_blobs(q + half) * (side[j].y * cover(rounded(q, half, r), px));
                }
            }
            bloom *= band;
        }
    } else if (shape == 2) {
        // Line: a glow rides along the bottom edge; all of it is masked to an ellipse around it.
        let reach = length((p - vec2<f32>(u.spot.x, size.y)) / vec2<f32>(78.0 * u.spot.y, 60.0 * u.spot.z));
        var m = 0.0;
        if (reach < 0.45) { m = mix(1.0, 0.5, reach / 0.45); } else if (reach < 1.0) { m = mix(0.5, 0.0, (reach - 0.45) / 0.55); }
        // The highlight at its heart.
        let hd = length((p - vec2<f32>(u.spot.x, size.y + 2.0)) / vec2<f32>(select(35.0, 24.0, dark) * u.spot.y, 28.0 * u.spot.z));
        var hl = 0.0;
        if (dark) {
            if (hd < 0.3) { hl = mix(0.38, 0.12, hd / 0.3); } else if (hd < 0.65) { hl = mix(0.12, 0.0, (hd - 0.3) / 0.35); }
        } else {
            if (hd < 0.35) { hl = mix(0.6, 0.25, hd / 0.35); } else if (hd < 0.7) { hl = mix(0.25, 0.0, (hd - 0.35) / 0.35); }
        }
        line = over(vec4<f32>(tint * hl, hl), ring_blobs(p)) * (m * line1);
        let sh = u.show.w * inner_edge(depth);
        glow = over(vec4<f32>(tint * sh, sh), glow_blobs(p)) * (m * edges(p, size) * inside);
    } else {
        // Flash: a plain 2 px ring.
        let line2 = cut * clamp(0.5 + (sd + 2.0) / px, 0.0, 1.0);
        line = vec4<f32>(u.flash.rgb * u.flash.a, u.flash.a) * line2;
    }

    line = filtered(line, u.filters.xy) * u.show.x;
    glow = filtered(glow, u.filters.xy) * u.show.y;
    bloom = filtered(bloom, u.filters.zw) * u.show.z;
    // The inner glow is the lowest layer, the line is over it and the bloom is on top.
    var color = over(bloom, over(line, glow));
    if (u.kind.w > 0.5) { color = to_linear(color); }
    return color;
}
