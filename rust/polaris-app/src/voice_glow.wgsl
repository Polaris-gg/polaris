// The light in the composer while somebody talks: the npm library `voice-glow` 0.3 as the Electron
// app wears it (see `assets/voice-glow-NOTICE.md`). Seven colors lie along the lower edge, in the
// border, as a soft light along the edges and as a halo that climbs with the voice, under a bent
// line with split colors; what is below that line shimmers. Sizes are in px, and y goes down.

struct Voice {
    // xy: the card's size. z: its corner radius. w: seconds.
    room: vec4<f32>,
    // x: how wide the lobes are, y: how high. z: px that the bend lifts them. w: how loud, 0 to 1,
    // the breath of a silent one included.
    sway: vec4<f32>,
    // How much shows of the border, the inner light, the halo and the bent line.
    shows: vec4<f32>,
    // x: how loud, without the breath. y: how much the light below the line shimmers, in px.
    // z: 1 on a light theme. w: 1 when what is painted on stores linear light (an sRGB format).
    kind: vec4<f32>,
    // x: from the middle, in px. y: how high it stands now. zw: its size.
    lobes: array<vec4<f32>, 7>,
    inks: array<vec4<f32>, 7>,
    // The bent line: its upper fringe, the one between, the lower one, and its core.
    line: array<vec4<f32>, 4>,
}

@group(0) @binding(0) var<uniform> u: Voice;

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

fn hash(at: vec2<f32>) -> f32 {
    var p = fract(at * vec2<f32>(0.1234, 0.4562));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let k = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(hash(i), hash(i + vec2<f32>(1.0, 0.0)), k.x),
        mix(hash(i + vec2<f32>(0.0, 1.0)), hash(i + vec2<f32>(1.0, 1.0)), k.x),
        k.y
    );
}

// `top` over `under`, both premultiplied.
fn over(top: vec4<f32>, under: vec4<f32>) -> vec4<f32> {
    return top + under * (1.0 - top.a);
}

// Px from the edge of the card pulled in by `inset`: less than 0 inside.
fn edge(p: vec2<f32>, inset: f32) -> f32 {
    let half = u.room.xy * 0.5 - inset;
    let r = max(u.room.z - inset, 0.0);
    let q = abs(p - u.room.xy * 0.5) - half + r;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// The seven lights: `size` as parts of their own, `drop` px below the edge, gone at `fade`.
fn lights(p: vec2<f32>, size: vec2<f32>, drop: f32, fade: f32, alpha: f32) -> vec4<f32> {
    var out = vec4<f32>(0.0);
    for (var i = 6; i >= 0; i--) {
        let lobe = u.lobes[i];
        let half = vec2<f32>(lobe.z * size.x * u.sway.x, max(lobe.w * size.y * u.sway.y * lobe.y, 0.01));
        let d = length((p - vec2<f32>(u.room.x * 0.5 + lobe.x, u.room.y + drop)) / half);
        let a = alpha * clamp(1.0 - d / fade, 0.0, 1.0);
        out = over(vec4<f32>(u.inks[i].rgb * a, a), out);
    }
    return out;
}

// What may be seen of a layer: an ellipse from the middle of the lower edge. Half of it is left at
// `half_at`, `late` at 0.85 (or nothing special there), and nothing at its rim.
fn window(p: vec2<f32>, wide: f32, high: f32, half_at: f32, late: f32) -> f32 {
    let d = length((p - vec2<f32>(u.room.x * 0.5, u.room.y)) / vec2<f32>(wide * 0.75 * u.sway.x, high * u.sway.y + u.sway.z));
    if (d <= half_at) { return mix(1.0, 0.5, d / half_at); }
    if (late > 0.0) {
        if (d <= 0.85) { return mix(0.5, late, (d - half_at) / (0.85 - half_at)); }
        return mix(late, 0.0, clamp((d - 0.85) / 0.15, 0.0, 1.0));
    }
    return mix(0.5, 0.0, clamp((d - half_at) / (1.0 - half_at), 0.0, 1.0));
}

// The height of the bent line over x: a bell, a little steeper on the left, whose ends rise again
// toward the corners.
fn bend(x: f32) -> f32 {
    let high = u.room.y;
    let t = u.room.x * 0.5;
    let reach = 170.0 * 0.75 * u.sway.x;
    let peak = min(high * 0.82, (64.0 * u.sway.y + u.sway.z) * 0.35);
    let l = clamp((x - t) / reach, -1.0, 1.0);
    let wide = 0.87 * select(1.12, 0.88, l < 0.0);
    let last = exp(-pow(1.0 / wide, 1.75));
    let bell = max((exp(-pow(abs(l) / wide, 1.75)) - last) / (1.0 - last), 0.0);
    let room = t + 15.0;
    let rise = room * 0.67;
    let tail = 0.59 * pow(clamp((abs(x - t) - rise) / (room - rise), 0.0, 1.0), 2.4);
    return high + 27.0 - peak * (bell + tail);
}

// How much of a line drawn along the bend covers this place. It is four lines on each other, the
// widest the faintest, and blurred.
fn stroke(p: vec2<f32>, wide: f32, blur: f32, strength: f32) -> f32 {
    let y = bend(p.x);
    let slope = bend(p.x + 0.5) - bend(p.x - 0.5);
    let d = abs(p.y - y) / sqrt(1.0 + slope * slope);
    var left = 1.0;
    left *= 1.0 - strength * 0.16 * (1.0 - smoothstep(wide * 0.5 - blur, wide * 0.5 + blur, d));
    left *= 1.0 - strength * 0.20 * (1.0 - smoothstep(wide * 0.36 - blur, wide * 0.36 + blur, d));
    left *= 1.0 - strength * 0.26 * (1.0 - smoothstep(wide * 0.23 - blur, wide * 0.23 + blur, d));
    left *= 1.0 - strength * 0.34 * (1.0 - smoothstep(wide * 0.11 - blur, wide * 0.11 + blur, d));
    return 1.0 - left;
}

fn inked(ink: vec4<f32>, a: f32) -> vec4<f32> {
    return vec4<f32>(ink.rgb * a, a);
}

fn to_linear(c: vec4<f32>) -> vec4<f32> {
    if (c.a <= 0.0) { return c; }
    let s = c.rgb / c.a;
    let low = s / 12.92;
    let high = pow((s + 0.055) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(high, low, s <= vec3<f32>(0.04045)) * c.a, c.a);
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let p = in.uv * u.room.xy;
    let inside = clamp(0.5 - edge(p, 0.0), 0.0, 1.0);
    if (inside <= 0.0) { return vec4<f32>(0.0); }
    let light = u.kind.z > 0.5;
    let secs = u.room.w;

    // Under the line the light is drawn from beside where it is.
    var q = p;
    let under = p.y - bend(p.x);
    if (under > 0.0) {
        let at = p + vec2<f32>(8.0 * sin(secs * 0.9), 4.0 * sin(secs * 0.6 + 1.3));
        let wave = noise(at * vec2<f32>(0.0276, 0.115)) * 0.67 + noise(at * vec2<f32>(0.0552, 0.23) + 17.0) * 0.33;
        q.x += (wave - 0.5) * u.kind.y;
    }

    // The soft light along the edges.
    let rim = 28.0;
    let far = u.room.xy - p;
    let v = clamp(max(1.0 - p.y / rim, 1.0 - far.y / rim), 0.0, 1.0);
    let h = clamp(max(1.0 - p.x / rim, 1.0 - far.x / rim), 0.0, 1.0);
    let inner = lights(q, vec2<f32>(0.585, 1.125), 0.0, 0.75, 0.46) * window(p, 170.0, 64.0, 0.45, 0.3) * (v + h - v * h);
    var out = inner * u.shows.y;

    // The border, whitest where the voice comes from.
    let ring = clamp(edge(p, 1.0) + 0.5, 0.0, 1.0);
    if (ring > 0.0) {
        let spot = length((p - vec2<f32>(u.room.x * 0.5, u.room.y + 2.0)) / vec2<f32>(select(30.0, 40.0, light) * u.sway.x, 30.0 * u.sway.y));
        var core = 0.0;
        if (light) {
            core = select(mix(0.22, 0.0, clamp((spot - 0.35) / 0.35, 0.0, 1.0)), mix(0.55, 0.22, spot / 0.35), spot < 0.35);
        } else {
            core = select(mix(0.14, 0.0, clamp((spot - 0.3) / 0.35, 0.0, 1.0)), mix(0.45, 0.14, spot / 0.3), spot < 0.3);
        }
        let hot = vec4<f32>(vec3<f32>(select(core, 0.0, light)), core);
        let drawn = over(hot, lights(p, vec2<f32>(0.65, 1.25), 2.0, 0.75, 1.0)) * window(p, 170.0, 64.0, 0.45, 0.0);
        out = over(drawn * ring * u.shows.x, out);
    }

    // The halo.
    let halo = lights(q, vec2<f32>(0.7475, 1.875), 0.0, 0.77, select(0.9, 0.7, light)) * window(p, 200.0, 130.0, 0.35, 0.0);
    out = over(halo * u.shows.z, out);

    // On white the middle is white again: else the colors would be mud there.
    if (light && under > -8.0) {
        let spot = length((p - vec2<f32>(u.room.x * 0.5, u.room.y)) / vec2<f32>(148.8 * u.sway.x, 86.8 * u.sway.y + u.sway.z));
        var wash = 1.0;
        if (spot > 0.36) { wash = mix(1.0, 0.83, clamp((spot - 0.36) / 0.24, 0.0, 1.0)); }
        if (spot > 0.6) { wash = mix(0.83, 0.0, clamp((spot - 0.6) / 0.232, 0.0, 1.0)); }
        let a = wash * smoothstep(-8.0, 8.0, under) * min(u.shows.x * 2.27, 1.0);
        out = over(vec4<f32>(a), out);
    }

    // The bent line.
    if (u.shows.w > 0.0) {
        let loud = u.kind.x;
        let wide = 30.1 * (1.0 + 0.35 * loud);
        let split = 0.89 * (0.35 + 0.65 * loud);
        let off = vec2<f32>(4.0 * split, -(4.0 + 12.0 * split));
        let strong = u.shows.w * select(0.42, 0.4, light);
        out = over(inked(u.line[3], strong * 0.3 * (1.0 - smoothstep(wide * 1.1 - 17.0, wide * 1.1 + 17.0, abs(p.y - bend(p.x))))), out);
        out = over(inked(u.line[0], stroke(p - off, wide, 5.6, strong)), out);
        out = over(inked(u.line[1], stroke(p - off * 0.35, wide, 5.6, strong * 0.55)), out);
        out = over(inked(u.line[2], stroke(p + off, wide, 5.6, strong)), out);
        out = over(inked(u.line[3], stroke(p, wide, 5.6, strong * 0.9)), out);
    }

    out *= inside;
    if (u.kind.w > 0.5) { out = to_linear(out); }
    return out;
}
