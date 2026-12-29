@group(0) @binding(0) var<uniform> view_projection: mat4x4<f32>;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec3<f32>,
};

@vertex
fn vs_main(@location(0) position: vec3<f32>, @location(1) uv: vec2<f32>,
           @location(2) color: vec4<f32>) -> VertexOut {
    var out: VertexOut;
    out.position = view_projection * vec4<f32>(position, 1.0);
    out.uv = uv;
    out.color = color.rgb;
    return out;
}

// A narrow highlight follows the face perimeter, never the internal triangle diagonal.
fn face_color(input: VertexOut) -> vec3<f32> {
    let edge = min(input.uv, vec2<f32>(1.0) - input.uv);
    let distance = min(edge.x, edge.y);
    let rim = 1.0 - smoothstep(0.0, max(0.008, fwidth(distance)), distance);
    return mix(input.color, vec3<f32>(1.0), 0.30 * rim);
}

@fragment
fn fs_unorm(input: VertexOut) -> @location(0) vec4<f32> {
    return vec4<f32>(face_color(input), 1.0);
}

@fragment
fn fs_srgb(input: VertexOut) -> @location(0) vec4<f32> {
    let c = face_color(input);
    let linear = select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
    return vec4<f32>(linear, 1.0);
}
