// Post-processing: the scene renders into an HDR (rgba16float) target and
// this pass resolves it to the swapchain with ACES filmic tonemapping,
// saturation and vignette, a screen-space sun bloom, and the underwater
// treatment (tint + refraction wobble).

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var scene: texture_2d<f32>;
@group(0) @binding(2) var scene_sampler: sampler;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) sun_uv: vec2<f32>,
    @location(2) sun_visible: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VsOut {
    var pos = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    let p = pos[vi];
    let uv = vec2<f32>(p.x * 0.5 + 0.5, 1.0 - (p.y * 0.5 + 0.5));

    // Project a far point along the sun direction: drives the bloom.
    var sun_uv = vec2<f32>(-1.0, -1.0);
    var visible = 0.0;
    let sun_world = globals.cam_pos.xyz + globals.sun_dir.xyz * 2000.0;
    let clip = globals.view_proj * vec4<f32>(sun_world, 1.0);
    if (clip.w > 0.0) {
        let ndc = clip.xy / clip.w;
        if (abs(ndc.x) <= 1.3 && abs(ndc.y) <= 1.3) {
            sun_uv = vec2<f32>(ndc.x * 0.5 + 0.5, ndc.y * 0.5 + 0.5);
            visible = 1.0;
        }
    }

    var out: VsOut;
    out.position = vec4<f32>(p, 0.0, 1.0);
    out.uv = uv;
    out.sun_uv = sun_uv;
    out.sun_visible = visible;
    return out;
}

fn sat_adjust(color: vec3<f32>, amount: f32) -> vec3<f32> {
    let l = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
    return mix(vec3<f32>(l), color, amount);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let t = globals.fog_params.y;
    let underwater = globals.fog_params.z;
    let exposure = globals.post_params.x;
    let saturation = globals.post_params.y;
    let vignette = globals.post_params.z;

    var uv = in.uv;
    if (underwater > 0.5) {
        // Refraction wobble.
        let w = vec2<f32>(
            sin(uv.y * 34.0 + t * 2.4),
            cos(uv.x * 29.0 - t * 2.1),
        ) * 0.0028;
        uv = uv + w;
    }

    var color = textureSample(scene, scene_sampler, uv).rgb;

    // Screen-space sun bloom: a soft halo around the projected sun plus a
    // subtle wide veil that brightens sun-facing scenes.
    if (in.sun_visible > 0.5 && underwater < 0.5) {
        let d = distance(uv * vec2<f32>(1.0, 1.0), in.sun_uv * vec2<f32>(1.0, 1.0));
        let halo = exp(-d * 22.0) * 0.9 + exp(-d * 4.5) * 0.22;
        color += globals.sun_color.rgb * halo * (0.25 + globals.sun_color.w * 0.75);
    }

    // Underwater grading: cool, hazy, slightly veiled.
    if (underwater > 0.5) {
        color = mix(color, color * vec3<f32>(0.44, 0.62, 0.82), 0.4);
        color = mix(color, vec3<f32>(0.04, 0.14, 0.26), 0.16);
    }

    color = aces_tone_map(color * exposure);
    color = sat_adjust(color, saturation);

    // Vignette: gentle, darker corners.
    let c = uv * (vec2<f32>(1.0) - uv);
    let v = pow(clamp(c.x * c.y * 16.0, 0.0, 1.0), vignette);
    color = color * (0.82 + 0.18 * v);

    return vec4<f32>(color, 1.0);
}
