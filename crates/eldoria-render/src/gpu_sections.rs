//! GPU storage for section meshes: vertex/index buffers keyed by section.

use std::collections::HashMap;

use eldoria_core::ChunkPos;
use eldoria_mesh::{PassMesh, SectionMesh};
use wgpu::util::DeviceExt;

/// Identifies one 16³ section of a chunk column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SectionKey {
    pub chunk: ChunkPos,
    pub section: u8,
}

/// Buffers for one render pass.
pub struct BufferSet {
    pub vertex: wgpu::Buffer,
    pub index: wgpu::Buffer,
    pub index_count: u32,
}

/// All GPU geometry of one section.
pub struct GpuSection {
    /// Section world origin (x, y, z).
    pub origin: [f32; 3],
    pub opaque: Option<BufferSet>,
    pub cutout: Option<BufferSet>,
    pub liquid: Option<BufferSet>,
}

/// Owned set of section meshes on the GPU.
#[derive(Default)]
pub struct GpuSectionStore {
    sections: HashMap<SectionKey, GpuSection>,
}

impl GpuSectionStore {
    pub fn len(&self) -> usize {
        self.sections.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    pub fn contains(&self, key: &SectionKey) -> bool {
        self.sections.contains_key(key)
    }

    pub fn remove(&mut self, key: &SectionKey) {
        self.sections.remove(key);
    }

    /// Upload (or replace) one section's geometry.
    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        key: SectionKey,
        mesh: &SectionMesh,
        origin: [f32; 3],
    ) {
        let make = |pass: &PassMesh| -> Option<BufferSet> {
            if pass.vertices.is_empty() || pass.indices.is_empty() {
                return None;
            }
            let vertex = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("section-vertices"),
                contents: bytemuck::cast_slice(&pass.vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let index = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("section-indices"),
                contents: bytemuck::cast_slice(&pass.indices),
                usage: wgpu::BufferUsages::INDEX,
            });
            Some(BufferSet {
                vertex,
                index,
                index_count: pass.indices.len() as u32,
            })
        };

        self.sections.insert(
            key,
            GpuSection {
                origin,
                opaque: make(&mesh.opaque),
                cutout: make(&mesh.cutout),
                liquid: make(&mesh.liquid),
            },
        );
    }

    /// Iterate all live sections.
    pub fn iter(&self) -> impl Iterator<Item = (&SectionKey, &GpuSection)> {
        self.sections.iter()
    }

    pub fn clear(&mut self) {
        self.sections.clear();
    }
}
