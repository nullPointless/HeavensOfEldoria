// Sky: fullscreen triangle with analytic gradient, sun disc and stars.

struct Globals {
    view_proj: mat4x4<f32>,
    cam_pos: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,      // rgb + day_light in w
    fog_color: vec4<f32>,      // rgb + fog_start in w
    fog_params: vec4<f32>,     // fog_end, time, underwater, day_factor
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_forward: vec4<f32>,
    sky_params: vec4<f32>,     // tan_half_fov, aspect, star_visibility, _
    sky_horizon: vec4<f32>,
    sky_zenith: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) ray_dir: vec3<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    // Fullscreen triangle.
    var pos = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    let p = pos[vi];

    // Reconstruct the world-space ray through this pixel from the camera
    // basis (no matrix inverse needed).
    let tan = globals.sky_params.x;
    let aspect = globals.sky_params.y;
    let ndc = vec2<f32>(p.x * aspect * tan, p.y * tan);
    let dir = normalize(
        globals.cam_forward.xyz + globals.cam_right.xyz * ndc.x + globals.cam_up.xyz * ndc.y,
    );

    var out: VsOut;
    out.position = vec4<f32>(p, 0.0, 1.0);
    out.ray_dir = dir;
    return out;
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dir = in.ray_dir;
    let day = globals.fog_params.w;          // 0 night .. 1 day
    let star_visibility = globals.sky_params.z;

    // Gradient: zenith above, horizon near y=0, darker below.
    let up = clamp(dir.y, 0.0, 1.0);
    var sky = mix(globals.sky_horizon.rgb, globals.sky_zenith.rgb, pow(up, 0.55));
    if (dir.y < 0.0) {
        sky = mix(sky, globals.sky_horizon.rgb * 0.45, clamp(-dir.y * 3.0, 0.0, 1.0));
    }

    // Sun disc + glow.
    let d = max(dot(dir, globals.sun_dir.xyz), 0.0);
    let disc = smoothstep(0.9994, 0.99985, d);
    let glow = pow(d, 32.0) * 0.18 + pow(d, 350.0) * 0.35;
    sky += globals.sun_color.rgb * (disc * 2.2 + glow) * day;

    // Stars: stable grid hash, faded by sky brightness.
    if (star_visibility > 0.0 && dir.y > 0.0) {
        let grid = floor(dir.xz / max(dir.y, 0.05) * 90.0);
        let h = hash12(grid);
        if (h > 0.995) {
            let twinkle = 0.6 + 0.4 * sin(globals.fog_params.y * 2.0 + h * 90.0);
            sky += vec3<f32>(star_visibility * twinkle * (h - 0.995) * 180.0);
        }
    }

    return vec4<f32>(sky, 1.0);
}
