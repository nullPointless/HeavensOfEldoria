// Shared WGSL prelude, concatenated in front of every shader module by
// `shader_manager` (WGSL has no include system). Keep this file
// self-contained: no `@group` declarations, only types, constants and
// functions. The Globals layout MUST match the Rust `Globals` struct
// (eldoria-render/src/globals.rs) — a unit test enforces the sizes.

struct Globals {
    view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,
    sun_dir: vec4<f32>,        // xyz: towards the sun; w: unused
    sun_color: vec4<f32>,      // rgb + day_light in w
    fog_color: vec4<f32>,      // rgb + fog_start in w
    fog_params: vec4<f32>,     // fog_end, time, underwater, day_factor
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_forward: vec4<f32>,
    sky_params: vec4<f32>,     // tan_half_fov, aspect, star_visibility, wind
    sky_horizon: vec4<f32>,
    sky_zenith: vec4<f32>,
    shadow_view_proj: mat4x4<f32>,
    shadow_params: vec4<f32>,  // 1/map_size, strength, fade_start, sun_height
    post_params: vec4<f32>,    // exposure, saturation, vignette, cloud_cover
};

// --- Light vertex packing -------------------------------------------------
// sky (0..15) | block (0..15) << 8 | shade (0..255) << 16 | wind << 24

fn unpack_sky(light: u32) -> f32 {
    return f32(light & 0xFFu) / 15.0;
}

fn unpack_block_light(light: u32) -> f32 {
    return f32((light >> 8u) & 0xFFu) / 15.0;
}

fn unpack_shade(light: u32) -> f32 {
    return f32((light >> 16u) & 0xFFu) / 255.0;
}

fn unpack_wind(light: u32) -> f32 {
    return f32((light >> 24u) & 0xFFu) / 255.0;
}

// --- Wind ------------------------------------------------------------------

/// Horizontal sway for a foliage vertex. `weight` comes from the mesher:
/// rooted bottom vertices of plants carry 0, tips carry the block's full
/// weight, leaves share a block-wide rustle weight. Gusts breathe slowly
/// over the whole field; ripples travel through it at a finer scale.
fn wind_offset(world_xz: vec2<f32>, time_s: f32, weight: f32, strength: f32) -> vec2<f32> {
    if (weight <= 0.0 || strength <= 0.0) {
        return vec2<f32>(0.0);
    }
    let gust = 0.65 + 0.35 * sin(time_s * 0.31);
    let phase = dot(world_xz, vec2<f32>(0.35, 0.61));
    let sway = sin(time_s * 1.6 + phase) + 0.55 * sin(time_s * 2.9 + phase * 1.3);
    let ripple = sin(time_s * 3.7 + phase * 2.3) * 0.3;
    let amp = 0.055 * strength * gust * weight;
    return vec2<f32>(sway + ripple, (sway * 0.6 - ripple * 0.4)) * amp;
}

// --- Hash noise ------------------------------------------------------------
// All-shader stable value noise (used by sky clouds and water normals).

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn hash13(p: vec3<f32>) -> f32 {
    var p3 = fract(p * 0.1031);
    p3 += dot(p3, p3.zyx + 31.32);
    return fract((p3.x + p3.y) * p3.z);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash12(i);
    let b = hash12(i + vec2<f32>(1.0, 0.0));
    let c = hash12(i + vec2<f32>(0.0, 1.0));
    let d = hash12(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm2(p: vec2<f32>) -> f32 {
    var v = 0.0;
    var amp = 0.5;
    var q = p;
    for (var i = 0; i < 4; i++) {
        v += value_noise(q) * amp;
        q = q * 2.03 + vec2<f32>(17.3, 9.1);
        amp *= 0.5;
    }
    return v;
}

// --- Color grading ----------------------------------------------------------

/// Narkowicz-fitted ACES tonemap (approximation of the filmic curve).
fn aces_tone_map(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}
