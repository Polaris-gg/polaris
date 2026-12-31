// A picture of a video over the whole window, as wide and high as it takes to fill it, with round
// corners. It comes as light, blue and red of their own (BT.709, 16 to 235).

struct Screen {
    // xy: the window's size in px. z: its corner radius. w: 1 when what is painted on stores
    // linear light (an sRGB format).
    room: vec4<f32>,
    // xy: the picture's size.
    size: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: Screen;
@group(0) @binding(1) var light: texture_2d<f32>;
@group(0) @binding(2) var blue: texture_2d<f32>;
@group(0) @binding(3) var red: texture_2d<f32>;
@group(0) @binding(4) var soft: sampler;

struct Out {
    @builtin(position) at: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle over the whole viewport, which iced sets to the window.
@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    var out: Out;
    out.at = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    // What does not fit is cut off on both sides alike.
    let part = u.room.xy / (u.size.xy * max(u.room.x / u.size.x, u.room.y / u.size.y));
    let at = (in.uv - 0.5) * part + 0.5;
    let y = (textureSampleLevel(light, soft, at, 0.0).r * 255.0 - 16.0) * 1.164384;
    let b = textureSampleLevel(blue, soft, at, 0.0).r * 255.0 - 128.0;
    let r = textureSampleLevel(red, soft, at, 0.0).r * 255.0 - 128.0;
    var color = clamp(vec3<f32>(y + 1.792741 * r, y - 0.213249 * b - 0.532909 * r, y + 2.112402 * b) / 255.0, vec3<f32>(0.0), vec3<f32>(1.0));
    if (u.room.w > 0.5) {
        color = select(pow((color + 0.055) / 1.055, vec3<f32>(2.4)), color / 12.92, color <= vec3<f32>(0.04045));
    }
    let q = abs((in.uv - 0.5) * u.room.xy) - u.room.xy * 0.5 + u.room.z;
    let edge = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - u.room.z;
    let there = clamp(0.5 - edge, 0.0, 1.0);
    return vec4<f32>(color * there, there);
}
