pub(super) mod textures;

use zerium_core::project::BlendMode;

use crate::engine::processing::visual::{
    gpu::{
        PROPERTY_WORD_SIZE, SCENE_FORMAT,
        device::{
            RenderDevice,
            interface::{GpuComposite, GpuItem},
        },
        plan::execution::RenderData,
        session::RenderSession,
        surface_size_bytes, texture_2d,
    },
    scene::{RenderError, RenderScene, RenderSize, RenderView, ShaderKind, SurfaceRect},
};

/// Immutable data shared by all draws in one frame.
struct FrameBuffers {
    item_buffer: wgpu::Buffer,
    properties: wgpu::Buffer,
}

pub(super) struct FrameResources {
    pub(super) composition_size: RenderSize,
    buffers: FrameBuffers,
    pub(super) scene: wgpu::TextureView,
    pub(super) output_input: wgpu::BindGroup,
    pub(super) transparent: wgpu::TextureView,
    pub(super) empty_layers: wgpu::TextureView,
}

/// Render targets and the small uniform that varies with the node's raster extent.
pub(super) struct NodeResources {
    uniform: Option<wgpu::Buffer>,
    pub(super) target: wgpu::TextureView,
}

fn render_target(
    device: &wgpu::Device,
    size: RenderSize,
    usage: wgpu::TextureUsages,
    label: &str,
) -> wgpu::TextureView {
    texture_2d(device, size, SCENE_FORMAT, usage, label).create_view(&Default::default())
}

impl FrameBuffers {
    fn satisfies(&self, plan: &RenderData) -> bool {
        self.item_buffer.size() / size_of::<GpuItem>() as u64 >= plan.items.len().max(1) as u64
            && self.properties.size() >= plan.properties.len().max(PROPERTY_WORD_SIZE) as u64
    }
}

impl FrameResources {
    pub(super) fn matches_scene(&self, scene: &RenderScene) -> bool {
        RenderSize::from(&self.scene) == scene.size
            && self.composition_size == scene.composition_size
    }
}

impl NodeResources {
    pub(super) fn uniform(&self) -> &wgpu::Buffer {
        self.uniform
            .as_ref()
            .expect("shader allocations have a uniform buffer")
    }

    pub(super) fn satisfies(&self, size: RenderSize, uniform_size: u64) -> bool {
        RenderSize::from(&self.target) == size
            && match &self.uniform {
                Some(buffer) => uniform_size > 0 && buffer.size() == uniform_size,
                None => uniform_size == 0,
            }
    }

    pub(super) fn size_bytes(&self) -> usize {
        surface_size_bytes(RenderSize::from(&self.target)).saturating_add(
            self.uniform
                .as_ref()
                .map_or(0, |buffer| buffer.size() as usize),
        )
    }
}

impl RenderSession {
    pub(super) fn item_bind_group(
        &self,
        frame: &FrameResources,
        resources: &NodeResources,
    ) -> wgpu::BindGroup {
        self.shared
            .gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("zerium-item-bindings"),
                layout: &self.shared.layouts.item,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: frame.buffers.item_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: frame.buffers.properties.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: resources.uniform().as_entire_binding(),
                    },
                ],
            })
    }

    pub(super) fn pass_bind_group(
        &self,
        frame: &FrameResources,
        resources: &NodeResources,
        kind: ShaderKind,
    ) -> wgpu::BindGroup {
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: resources.uniform().as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: frame.buffers.properties.as_entire_binding(),
            },
        ];
        let layout = if let ShaderKind::Compute { .. } = kind {
            entries.push(wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&resources.target),
            });
            &self.shared.layouts.compute
        } else {
            &self.shared.layouts.pass
        };
        self.shared
            .gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("zerium-pass-bindings"),
                layout,
                entries: &entries,
            })
    }
}

fn storage_buffer(
    device: &wgpu::Device,
    size: usize,
    label: &str,
) -> Result<wgpu::Buffer, RenderError> {
    let limits = device.limits();
    if size as u64 > limits.max_buffer_size || size as u64 > limits.max_storage_buffer_binding_size
    {
        return Err(RenderError::ResourceLimit(format!(
            "{label} exceeds GPU limits"
        )));
    }
    Ok(device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    }))
}

impl FrameBuffers {
    fn new(device: &wgpu::Device, plan: &RenderData) -> Result<FrameBuffers, RenderError> {
        let capacity = |len: usize, minimum| {
            len.max(minimum)
                .checked_next_power_of_two()
                .ok_or_else(|| RenderError::ResourceLimit("frame buffer capacity overflow".into()))
        };
        let item_capacity = capacity(plan.items.len(), 1)?;
        let property_capacity = capacity(plan.properties.len(), PROPERTY_WORD_SIZE)?;
        let item_bytes = item_capacity
            .checked_mul(size_of::<GpuItem>())
            .ok_or_else(|| RenderError::ResourceLimit("item buffer size overflow".into()))?;
        let item_buffer = storage_buffer(device, item_bytes, "zerium-frame-items")?;
        let properties = storage_buffer(device, property_capacity, "zerium-frame-properties")?;
        Ok(FrameBuffers {
            item_buffer,
            properties,
        })
    }

    fn upload(&self, queue: &wgpu::Queue, data: &RenderData) {
        if !data.items.is_empty() {
            queue.write_buffer(&self.item_buffer, 0, bytemuck::cast_slice(&data.items));
        }
        if !data.properties.is_empty() {
            queue.write_buffer(&self.properties, 0, &data.properties);
        }
    }
}

impl FrameResources {
    pub(super) fn upload(
        &mut self,
        shared: &RenderDevice,
        data: &RenderData,
    ) -> Result<(), RenderError> {
        // Growing the buffers preserves the current image and output geometry.
        if !self.buffers.satisfies(data) {
            self.buffers = FrameBuffers::new(&shared.gpu.device, data)?;
        }
        self.buffers.upload(&shared.gpu.queue, data);
        Ok(())
    }

    pub(super) fn new(
        shared: &RenderDevice,
        scene: &RenderScene,
        plan: &RenderData,
    ) -> Result<FrameResources, RenderError> {
        let buffers = FrameBuffers::new(&shared.gpu.device, plan)?;
        let target = render_target(
            &shared.gpu.device,
            scene.size,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            "zerium-scene-linear-texture",
        );
        let info = shared.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("zerium-output-info"),
            size: size_of::<GpuComposite>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let viewport = SurfaceRect::viewport(scene.composition_size);
        shared.gpu.queue.write_buffer(
            &info,
            0,
            bytemuck::bytes_of(&GpuComposite::new(
                scene.size,
                viewport,
                scene.size,
                viewport,
                RenderView::default(),
                BlendMode::Normal,
            )),
        );
        let output_input = shared.composite_input_bind_group(&target, &info);
        let empty = render_target(
            &shared.gpu.device,
            RenderSize {
                width: 1,
                height: 1,
            },
            wgpu::TextureUsages::TEXTURE_BINDING,
            "zerium-empty-input",
        );
        Ok(FrameResources {
            composition_size: scene.composition_size,
            buffers,
            scene: target,
            output_input,
            empty_layers: super::images::array_view(empty.texture()),
            transparent: empty,
        })
    }
}

impl NodeResources {
    pub(super) fn new(device: &wgpu::Device, size: RenderSize, uniform_size: u64) -> NodeResources {
        let uniform = (uniform_size > 0).then(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("zerium-node-uniform"),
                size: uniform_size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let target = render_target(
            device,
            size,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            "zerium-node-target",
        );
        NodeResources { uniform, target }
    }
}
