//! Shader sources: embedded at compile time, hot-reloadable from disk in
//! debug builds, and validated with naga (the same compiler wgpu uses) in a
//! unit test so shader errors surface in CI without a GPU.

use std::path::PathBuf;
use std::time::SystemTime;

/// The three shader modules.
#[derive(Debug, Clone, Default)]
pub struct ShaderSources {
    pub terrain: String,
    pub water: String,
    pub sky: String,
    mtimes: Option<Vec<SystemTime>>,
}

/// Embedded fallbacks (always available).
pub const EMBEDDED_TERRAIN: &str = include_str!("../shaders/terrain.wgsl");
pub const EMBEDDED_WATER: &str = include_str!("../shaders/water.wgsl");
pub const EMBEDDED_SKY: &str = include_str!("../shaders/sky.wgsl");

/// The shader directory next to the crate source. Present in checkouts and
/// during `cargo run` from the workspace.
pub fn shader_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("shaders")
}

impl ShaderSources {
    /// Load from disk when available, falling back to the embedded copies.
    pub fn load() -> Self {
        let dir = shader_dir();
        let read = |name: &str, embedded: &str| -> (String, Option<SystemTime>) {
            let path = dir.join(name);
            match std::fs::read_to_string(&path) {
                Ok(src) => {
                    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                    (src, mtime)
                }
                Err(_) => (embedded.to_owned(), None),
            }
        };
        let (terrain, t) = read("terrain.wgsl", EMBEDDED_TERRAIN);
        let (water, w) = read("water.wgsl", EMBEDDED_WATER);
        let (sky, s) = read("sky.wgsl", EMBEDDED_SKY);
        Self {
            terrain,
            water,
            sky,
            mtimes: Some(vec![t, w, s].into_iter().flatten().collect()),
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
            .unwrap_or(false)
    }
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
        // which is included in `Capabilities::all()`.
        for (name, src) in [
            ("terrain", EMBEDDED_TERRAIN),
            ("water", EMBEDDED_WATER),
            ("sky", EMBEDDED_SKY),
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
        ] {
            if let Err(e) = validate_wgsl(src) {
                panic!("{name}.wgsl (disk copy) failed validation: {e}");
            }
        }
    }
}
