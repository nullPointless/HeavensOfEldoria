//! Shader sources: embedded at compile time, hot-reloadable from disk in
//! debug builds, and validated with naga (the same compiler wgpu uses) in a
//! unit test so shader errors surface in CI without a GPU.
//!
//! WGSL has no include system, so every module is assembled as
//! `common.wgsl` + its own file at load time. The shared prelude owns the
//! `Globals` struct, light unpacking, the wind field, noise and the tone
//! map — one place to change them all.

use std::path::PathBuf;
use std::time::SystemTime;

/// Shared prelude (types + functions, no bindings).
pub const EMBEDDED_COMMON: &str = include_str!("../shaders/common.wgsl");

/// The assembled shader modules.
#[derive(Debug, Clone, Default)]
pub struct ShaderSources {
    pub terrain: String,
    pub water: String,
    pub sky: String,
    pub shadow: String,
    pub post: String,
    mtimes: Option<Vec<SystemTime>>,
}

/// Embedded fallbacks (always available).
const EMBEDDED_TERRAIN: &str = include_str!("../shaders/terrain.wgsl");
const EMBEDDED_WATER: &str = include_str!("../shaders/water.wgsl");
const EMBEDDED_SKY: &str = include_str!("../shaders/sky.wgsl");
const EMBEDDED_SHADOW: &str = include_str!("../shaders/shadow.wgsl");
const EMBEDDED_POST: &str = include_str!("../shaders/post.wgsl");

/// The shader directory next to the crate source. Present in checkouts and
/// during `cargo run` from the workspace.
pub fn shader_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("shaders")
}

const SHADER_FILES: [(&str, &str); 5] = [
    ("terrain.wgsl", EMBEDDED_TERRAIN),
    ("water.wgsl", EMBEDDED_WATER),
    ("sky.wgsl", EMBEDDED_SKY),
    ("shadow.wgsl", EMBEDDED_SHADOW),
    ("post.wgsl", EMBEDDED_POST),
];

impl ShaderSources {
    /// Load from disk when available, falling back to the embedded copies.
    pub fn load() -> Self {
        let dir = shader_dir();
        let mut sources = Vec::with_capacity(SHADER_FILES.len());
        let mut mtimes = Vec::new();
        for (name, embedded) in SHADER_FILES {
            let path = dir.join(name);
            match std::fs::read_to_string(&path) {
                Ok(src) => {
                    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                    sources.push(src);
                    if let Some(t) = mtime {
                        mtimes.push(t);
                    }
                }
                Err(_) => sources.push(embedded.to_owned()),
            }
        }
        let [terrain, water, sky, shadow, post] = &sources[..] else {
            unreachable!("five shader files");
        };
        Self {
            terrain: assemble(terrain),
            water: assemble(water),
            sky: assemble(sky),
            shadow: assemble(shadow),
            post: assemble(post),
            mtimes: Some(mtimes),
        }
    }

    /// True when any on-disk shader changed since load (hot reload check).
    pub fn sources_changed(&self) -> bool {
        let Some(ref mtimes) = self.mtimes else {
            return false;
        };
        let dir = shader_dir();
        let check = |name: &str, i: usize| -> Option<bool> {
            let mtime = std::fs::metadata(dir.join(name))
                .and_then(|m| m.modified())
                .ok()?;
            Some(mtime != mtimes.get(i).copied().unwrap_or(SystemTime::UNIX_EPOCH))
        };
        check("terrain.wgsl", 0)
            .or(check("water.wgsl", 1))
            .or(check("sky.wgsl", 2))
            .or(check("shadow.wgsl", 3))
            .or(check("post.wgsl", 4))
            .or(check("common.wgsl", 5))
            .unwrap_or(false)
    }
}

/// Prepend the shared prelude to a module body.
fn assemble(body: &str) -> String {
    format!("{EMBEDDED_COMMON}\n{body}")
}

/// Validate a WGSL source with naga. Returns the parsed module.
pub fn validate_wgsl(source: &str) -> Result<(), String> {
    let module =
        naga::front::wgsl::parse_str(source).map_err(|e| format!("WGSL parse error: {e}"))?;
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    validator
        .validate(&module)
        .map(|_| ())
        .map_err(|e| format!("WGSL validation error: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression test: array textures sample with the layer as a separate
    /// argument (`textureSample(t, s, uv, layer)`), not packed into vec3
    /// coordinates.
    #[test]
    fn texture_array_sampling_syntax_is_valid() {
        let src = r#"
            @group(0) @binding(1) var t: texture_2d_array<f32>;
            @group(0) @binding(2) var s: sampler;
            @fragment
            fn f() -> @location(0) vec4<f32> {
                return textureSample(t, s, vec2<f32>(0.5, 0.5), 0u);
            }
        "#;
        assert!(validate_wgsl(src).is_ok());
    }

    #[test]
    fn embedded_shaders_parse_and_validate() {
        // Note: push constants require the naga "push constants" capability
        // which is included in `Capabilities::all()`. Depth comparison
        // sampling requires the "comparision sampling" capability, also
        // included.
        for (name, src) in [
            ("terrain", ShaderSources::load().terrain.as_str()),
            ("water", ShaderSources::load().water.as_str()),
            ("sky", ShaderSources::load().sky.as_str()),
            ("shadow", ShaderSources::load().shadow.as_str()),
            ("post", ShaderSources::load().post.as_str()),
        ] {
            if let Err(e) = validate_wgsl(src) {
                panic!("{name}.wgsl failed validation: {e}");
            }
        }
    }

    #[test]
    fn disk_shaders_when_present_are_valid() {
        let s = ShaderSources::load();
        for (name, src) in [
            ("terrain", &s.terrain),
            ("water", &s.water),
            ("sky", &s.sky),
            ("shadow", &s.shadow),
            ("post", &s.post),
        ] {
            if let Err(e) = validate_wgsl(src) {
                panic!("{name}.wgsl (disk copy) failed validation: {e}");
            }
        }
    }

    /// Every assembled module must agree with the Rust-side Globals: the
    /// uniform block's size (in bytes) is asserted against `Globals::WGSL_SIZE`.
    #[test]
    fn globals_block_size_matches_rust_struct() {
        let sources = ShaderSources::load();
        for (name, src) in [
            ("terrain", sources.terrain.as_str()),
            ("water", sources.water.as_str()),
            ("shadow", sources.shadow.as_str()),
            ("post", sources.post.as_str()),
        ] {
            let module = naga::front::wgsl::parse_str(src)
                .unwrap_or_else(|e| panic!("{name}.wgsl failed to parse: {e}"));
            let mut found = 0usize;
            for (_, var) in module.global_variables.iter() {
                if var.space == naga::AddressSpace::Uniform {
                    let size = module.types[var.ty].inner.size(module.to_ctx()) as usize;
                    assert_eq!(
                        size,
                        crate::globals::Globals::WGSL_SIZE as usize,
                        "{name}.wgsl: Globals block size {size} != Rust WGSL_SIZE"
                    );
                    found += 1;
                }
            }
            assert!(found >= 1, "{name}.wgsl: no uniform block found");
        }
    }
}
