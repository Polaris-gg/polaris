// The flames of a keyword level round the composer: the Electron app's own shader
// (`apps/web/src/polaris/fx/flameShader.ts`). Noise scrolled upward shapes tongues of fire
// outside the composer's rounded card, tallest over its top edge, climbing the sides and only a
// glow under it, coloured as a hot body is, with embers rising above. Inside the card only a thin
// border burns, so what is written stays readable. Sizes are in px, and y goes up.

struct Fire {
    // xy: the size of what is painted. z: the card's corner radius. w: seconds.
    room: vec4<f32>,
    // The card in it: left, bottom, right, top.
    card: vec4<f32>,
    // x: how much of it all is there, 0 to 1. y: octaves of the noise, 4 or 2.
    // z: 1 with embers. w: 1 on a light theme.
    look: vec4<f32>,
    // x: 1 when what is painted on stores linear light (an sRGB format).
    kind: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: Fire;

struct Out {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle over the whole viewport, which iced sets to the room.
@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    var out: Out;
    out.at = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

// The pattern comes round again after this many cells, which keeps the numbers small enough to
// stay exact however long a turn runs.
const ROUND: f32 = 289.0;

fn hash(at: vec2<f32>) -> f32 {
    var p = at - ROUND * floor(at / ROUND);
    p = fract(p * vec2<f32>(123.34, 456.21));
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

fn fbm(at: vec2<f32>) -> f32 {
    var p = at;
    var value = 0.0;
    var amplitude = 0.5;
    for (var i = 0; i < i32(u.look.y); i++) {
        value += amplitude * noise(p);
        p = p * 2.03 + vec2<f32>(1.7, 9.2);
        amplitude *= 0.5;
    }
    return value;
}

// Deep red, orange, gold, white-hot.
fn fire_color(t: f32) -> vec3<f32> {
    var color = mix(vec3<f32>(0.45, 0.02, 0.0), vec3<f32>(0.86, 0.15, 0.02), smoothstep(0.0, 0.3, t));
    color = mix(color, vec3<f32>(1.0, 0.45, 0.06), smoothstep(0.25, 0.55, t));
    color = mix(color, vec3<f32>(1.0, 0.76, 0.26), smoothstep(0.5, 0.8, t));
    return mix(color, vec3<f32>(1.0, 0.96, 0.84), smoothstep(0.82, 1.0, t));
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
    let p = vec2<f32>(in.uv.x, 1.0 - in.uv.y) * u.room.xy;
    let secs = u.room.w;
    let light = u.look.w > 0.5;
    let center = (u.card.xy + u.card.zw) * 0.5;
    let half_size = (u.card.zw - u.card.xy) * 0.5;
    let radius = min(u.room.z, min(half_size.x, half_size.y));

    // How far outside the card this is; negative inside.
    let q = abs(p - center) - half_size + radius;
    let d = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
    if (d <= -2.0) { return vec4<f32>(0.0); }

    // Which way this stretch of the edge faces: 1 on the top edge, 0 on the sides.
    let outward = sign(p - center) * max(q, vec2<f32>(0.0));
    let reach = length(outward);
    var facing = sign(p.y - center.y);
    if (reach > 0.0) { facing = outward.y / reach; }
    var edge_height = mix(4.0, 30.0, smoothstep(-0.4, 0.95, facing));
    // Slow swells along the edge, so that some stretches flare taller than others.
    edge_height *= 0.7 + 0.65 * noise(vec2<f32>(p.x * 0.012 + p.y * 0.012, secs * 0.45));

    // Tongues: tall, bent noise scrolled upward, so that fire climbs the sides too. One burns
    // where the noise beats the height over the edge, which leaves dark gaps between them.
    let outside = max(d, 0.0);
    let h = outside / edge_height;
    var np = vec2<f32>(p.x * 0.06, p.y * 0.022 - secs * 1.5);
    np.x += 0.55 * fbm(np * 0.7 + vec2<f32>(secs * 0.25, 0.0));
    let n = fbm(np) * 0.75 + fbm(np * 2.6 + vec2<f32>(0.0, -secs * 1.2)) * 0.25;
    var body = smoothstep(0.0, 0.35, n * 1.35 - h * 0.95 - 0.12);
    if (d <= 0.0) { body = smoothstep(-2.0, 0.0, d) * 0.55; }
    // Hottest at the foot, cooling toward the tips.
    let heat = body * clamp(1.0 - h * 0.85, 0.0, 1.0) * (0.55 + 0.5 * n);
    // The fire lights what is round it.
    var glow = 0.0;
    if (d > 0.0) { glow = exp(-outside / 9.0) * 0.22 * (0.7 + 0.3 * n); }

    // Embers: a few sparks drifting up and sideways over the top edge.
    var spark = 0.0;
    if (u.look.z > 0.5) {
        let cell = vec2<f32>(p.x / 16.0, (p.y - secs * 30.0) / 16.0);
        let id = floor(cell);
        let pick = hash(id);
        if (pick > 0.84) {
            var at = vec2<f32>(hash(id + 3.1), hash(id + 7.7));
            at.x += 0.25 * sin(secs * 2.0 + pick * 40.0);
            let dist = length(fract(cell) - at) * 16.0;
            let band = smoothstep(6.0, 14.0, d) * (1.0 - smoothstep(24.0, 38.0, d));
            spark = (1.0 - smoothstep(0.0, 1.6, dist)) * band * smoothstep(0.3, 0.9, facing);
            spark *= 0.6 + 0.4 * sin(secs * 9.0 + pick * 70.0);
        }
    }

    let t = clamp(heat * 1.25 + spark, 0.0, 1.0);
    // White-hot and pale gold vanish on paper and the darkest reds look like smudges there, so a
    // light theme keeps to the middle of the colours.
    let color = fire_color(select(t, mix(0.22, 0.72, t), light));
    var alpha = body * (0.35 + 0.65 * clamp(1.0 - h * 0.6, 0.0, 1.0)) + spark;
    alpha = clamp(alpha * select(1.0, 1.25, light), 0.0, 1.0);
    glow *= select(1.0, 0.5, light);
    let lit = color * alpha + vec3<f32>(1.0, 0.38, 0.08) * glow;
    let all = clamp(alpha + glow, 0.0, 1.0);
    // Premultiplied, and never brighter than it covers.
    var out = vec4<f32>(min(lit, vec3<f32>(all)), all);
    if (u.kind.x > 0.5) { out = to_linear(out); }
    return out * u.look.x;
}
