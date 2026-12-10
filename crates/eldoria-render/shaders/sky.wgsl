// Sky: fullscreen triangle with an analytic gradient, sun disc and glow,
// stars and a drifting procedural cloud layer lit by the sun.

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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dir = in.ray_dir;
    let t = globals.fog_params.y;
    let day = globals.fog_params.w;      // 0 night .. 1 day
    let star_visibility = globals.sky_params.z;

    // Gradient: zenith above, horizon near y=0, darker below.
    let up = clamp(dir.y, 0.0, 1.0);
    var sky = mix(globals.sky_horizon.rgb, globals.sky_zenith.rgb, pow(up, 0.55));
    if (dir.y < 0.0) {
        sky = mix(sky, globals.sky_horizon.rgb * 0.45, clamp(-dir.y * 3.0, 0.0, 1.0));
    }

    // Sun disc + layered glow that reads as atmospheric scattering. The
    // disc is deliberately larger than physical — a Minecraft-shader sun.
    let d = max(dot(dir, globals.sun_dir.xyz), 0.0);
    let disc = smoothstep(0.9988, 0.99975, d);
    let glow = pow(d, 24.0) * 0.12 + pow(d, 120.0) * 0.28 + pow(d, 600.0) * 0.6;
    // Warm terminator glow around the sun near dawn/dusk.
    let dusk_boost = 1.0 - smoothstep(0.0, 0.5, globals.shadow_params.w);
    sky += globals.sun_color.rgb * (disc * 3.2 + glow * (1.0 + dusk_boost * 0.8)) * day;

    // Moon: a small cool disc opposite the sun, visible through the night.
    let m = dot(dir, -globals.sun_dir.xyz);
    if (m > 0.0) {
        let moon = smoothstep(0.99955, 0.99985, m);
        let moon_glow = pow(m, 400.0) * 0.14;
        sky += vec3<f32>(0.86, 0.9, 1.0) * (moon * 1.5 + moon_glow) * (1.0 - day);
    }

    // Stars: stable grid hash, faded by sky brightness and clouds.
    if (star_visibility > 0.0 && dir.y > 0.0) {
        let grid = floor(dir.xz / max(dir.y, 0.05) * 90.0);
        let h = hash12(grid);
        if (h > 0.995) {
            let twinkle = 0.6 + 0.4 * sin(t * 2.0 + h * 90.0);
            sky += vec3<f32>(star_visibility * twinkle * (h - 0.995) * 180.0);
        }
    }

    // Clouds: a drifting fbm sheet on a plane above the camera. Coverage
    // and density come from post_params.w (cloud_cover).
    let cloud_cover = globals.post_params.w;
    if (cloud_cover > 0.01 && dir.y > 0.015) {
        let h = 260.0 + fbm2(dir.xz * 6.0) * 40.0;   // slight sheet relief
        let cam = globals.cam_pos.xyz;
        let p = cam.xz + dir.xz / dir.y * h;
        let wind = vec2<f32>(t * 3.1, t * 1.7);
        var c = fbm2((p + wind) * 0.0038);
        c = c * 0.75 + fbm2((p + wind * 2.3) * 0.011) * 0.25;

        let threshold = mix(0.66, 0.26, cloud_cover);
        let density = smoothstep(threshold, threshold + 0.28, c);
        // Horizon fade and a soft bottom.
        let horizon_fade = smoothstep(0.015, 0.16, dir.y);

        // Shading: bright tops toward the sun, shaded undersides, and a
        // silver lining where the sun grazes the cloud edges.
        let d_sun = max(dot(dir, globals.sun_dir.xyz), 0.0);
        let sun_amt = d_sun * 0.5 + 0.5;
        var cloud_col = mix(vec3<f32>(0.66, 0.7, 0.78), vec3<f32>(1.1, 1.06, 1.0), sun_amt);
        cloud_col = cloud_col * (0.25 + 0.75 * day);
        // Dawn/dusk tinting.
        cloud_col = mix(cloud_col, cloud_col * vec3<f32>(1.15, 0.78, 0.6), dusk_boost * 0.55);
        // Silver lining on sun-facing edges.
        let edge = density * (1.0 - density) * 4.0;
        cloud_col += globals.sun_color.rgb * edge * pow(d_sun, 6.0) * day * 0.6;

        let a = density * horizon_fade * 0.9;
        sky = mix(sky, cloud_col, a);
    }

    return vec4<f32>(sky, 1.0);
}
