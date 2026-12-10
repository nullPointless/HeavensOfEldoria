// Water rendering: animated surface waves, procedural ripple normals,
// fresnel sky reflection, a shadowed sun specular and a refraction-style
// distortion of its own tile texture.

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var tiles: texture_2d_array<f32>;
@group(0) @binding(2) var tiles_sampler: sampler;
@group(0) @binding(3) var shadow_map: texture_depth_2d;
@group(0) @binding(4) var shadow_cmp: sampler_comparison;

var<push_constant> section_origin: vec4<f32>;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) layer: u32,
    @location(3) light_packed: u32,
};

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) layer: u32,
    @location(2) world_pos: vec3<f32>,
    @location(3) sky_block: vec2<f32>,
    @location(4) shade: f32,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var world = in.pos + section_origin.xyz;
    // Wave only surface vertices: flowing streams expose fractional
    // heights between a trickle and a full source; column sides are
    // integer-aligned and stay rigid.
    let frac = world.y - floor(world.y);
    if (frac > 0.06 && frac < 0.95) {
        let t = globals.fog_params.y;
        let swell = sin(t * 1.7 + world.x * 0.9 + world.z * 0.7);
        let chop = sin(t * 2.6 + world.x * 1.9 - world.z * 1.3) * 0.35;
        world.y = world.y + (swell + chop) * 0.04;
    }
    var out: VsOut;
    out.position = globals.view_proj * vec4<f32>(world, 1.0);
    out.uv = in.uv;
    out.layer = in.layer;
    out.world_pos = world;
    out.sky_block = vec2<f32>(unpack_sky(in.light_packed), unpack_block_light(in.light_packed));
    out.shade = unpack_shade(in.light_packed);
    return out;
}

/// Two scrolling noise octaves perturbed into a ripple normal.
fn water_normal(world_pos: vec3<f32>, t: f32) -> vec3<f32> {
    let p = world_pos.xz;
    let n1 = fbm2(p * 1.4 + vec2<f32>(t * 0.35, t * 0.21));
    let n2 = fbm2(p * 3.1 - vec2<f32>(t * 0.52, t * 0.34));
    let dx = (n1 - 0.5) * 0.35 + (n2 - 0.5) * 0.18;
    let dz = (n1 - 0.5) * 0.18 + (n2 - 0.5) * 0.35;
    return normalize(vec3<f32>(-dx, 1.0, -dz));
}

/// 9-tap PCF sun shadow, identical math to terrain.wgsl — see the notes
/// there for the branch-free structure and the zero-to-one depth convention.
fn sun_shadow(world_pos: vec3<f32>) -> f32 {
    let strength = globals.shadow_params.y;
    let fade_start = globals.shadow_params.z;
    let dist = distance(globals.cam_pos.xyz, world_pos);
    let fade = smoothstep(fade_start, fade_start + 32.0, dist);

    let sc = globals.shadow_view_proj * vec4<f32>(world_pos, 1.0);
    let ndc = vec2<f32>(sc.x / sc.w, sc.y / sc.w);
    let uv = ndc * 0.5 + vec2<f32>(0.5);
    let depth_ref = sc.z / sc.w - 0.0009;

    let texel = globals.shadow_params.x;
    let rot = hash12(world_pos.xz + vec2<f32>(world_pos.y * 17.0, world_pos.y * 31.0)) * 6.28318;
    let c = cos(rot);
    let s = sin(rot);
    var acc = 0.0;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let o = vec2<f32>(f32(i), f32(j)) * texel;
            let rotated = vec2<f32>(o.x * c - o.y * s, o.x * s + o.y * c);
            acc += textureSampleCompare(shadow_map, shadow_cmp, uv + rotated, depth_ref);
        }
    }
    let lit = acc / 9.0;
    let inside = 1.0 - step(1.0, max(abs(ndc.x), abs(ndc.y)));
    let lit_masked = max(lit * inside, 1.0 - inside);
    let floor = 1.0 - strength * 0.66;
    let shadowed = mix(floor, 1.0, lit_masked);
    let sun_up = step(0.001, strength);
    return mix(shadowed, 1.0, fade) * sun_up + (1.0 - sun_up);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let t = globals.fog_params.y;
    let day = globals.sun_color.w;
    let n = water_normal(in.world_pos, t);
    let v = normalize(globals.cam_pos.xyz - in.world_pos);
    let shadow = sun_shadow(in.world_pos);

    // The tile texture swims with the ripples (a refraction hint).
    let drift = vec2<f32>(n.x, n.z) * 0.05;
    let albedo = textureSample(tiles, tiles_sampler, in.uv + drift, in.layer).rgb;

    let sky_l = pow(in.sky_block.x, 1.45);
    let block_l = in.sky_block.y;
    let ndl = max(dot(n, globals.sun_dir.xyz), 0.0);
    var light = globals.sun_color.rgb * 1.25 * ndl * shadow * day * sky_l
        + vec3<f32>(0.50, 0.66, 0.92) * sky_l * day * 0.35
        + vec3<f32>(block_l * block_l) * vec3<f32>(1.0, 0.82, 0.58);
    light = min(light, vec3<f32>(1.4));
    var body = albedo * light * in.shade;

    // Analytic sky reflection: evaluate the same gradient + sun glow the
    // sky shader draws along the reflected ray, so the sun visibly glints
    // on the surface and the water matches the sky's mood.
    let r = reflect(-v, n);
    let r_up = clamp(r.y, 0.0, 1.0);
    var refl = mix(globals.sky_horizon.rgb, globals.sky_zenith.rgb, pow(r_up, 0.55));
    let d_r = max(dot(r, globals.sun_dir.xyz), 0.0);
    refl = refl + globals.sun_color.rgb * (smoothstep(0.9955, 0.99985, d_r) * 3.0 + pow(d_r, 260.0) * 0.6) * day;

    // Schlick fresnel: opaque straight down, mirror-like at grazing angles.
    let f = 0.025 + 0.975 * pow(1.0 - max(dot(v, n), 0.0), 5.0);
    body = mix(body, refl * (0.3 + 0.7 * in.shade), clamp(f, 0.0, 0.92));

    // A tight sun glitter riding the ripple normals.
    let h = normalize(v + globals.sun_dir.xyz);
    let spec = pow(max(dot(n, h), 0.0), 220.0);
    body = body + globals.sun_color.rgb * spec * shadow * day * 3.0;

    let dist = distance(in.world_pos, globals.cam_pos.xyz);
    let ff = smoothstep(globals.fog_color.w, globals.fog_params.x, dist);
    body = mix(body, globals.fog_color.rgb, ff);

    let alpha = clamp(0.58 + f * 0.34, 0.0, 0.9);
    return vec4<f32>(body, alpha);
}
