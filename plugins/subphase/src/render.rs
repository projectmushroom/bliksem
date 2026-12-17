use crate::{Frame, flux, hud};
use wgpu::*;

const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
const SHADER: &str = concat!(include_str!("show.wgsl"), "\n", include_str!("stage.wgsl"));

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    params: [[f32; 4]; 8],
    rows: [[f32; 4]; crate::audio::ROWS],
    wipe: f32,
    padding: [f32; 3],
}

struct History {
    views: [TextureView; 2],
    feedback: [BindGroup; 2],
    present: [BindGroup; 2],
    size: [u32; 2],
    next: usize,
}

/// Device-local resources only. The host owns the window, swapchain and submission.
pub struct Renderer {
    device: Device,
    scene: RenderPipeline,
    present: RenderPipeline,
    sampler: Sampler,
    uniforms: Buffer,
    srgb: bool,
    history: Option<History>,
    flux_id: u64,
    hud: Texture,
    ink: Texture,
    labels: [String; 2],
}

fn texture(device: &Device, [width, height]: [u32; 2], usage: TextureUsages) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: Some("Subphase"),
        size: Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: FORMAT,
        usage: usage | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

impl Renderer {
    pub fn new(device: &Device, format: TextureFormat) -> Self {
        Self::with_curvature(device, format, 0.045)
    }

    /// Set the barrel coefficient once at pipeline creation. A host that
    /// bends the final composite can pass zero for an embedded layer.
    pub fn with_curvature(device: &Device, format: TextureFormat, curve: f32) -> Self {
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Subphase"),
            source: ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = |name: &str, format: TextureFormat| {
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(name),
                layout: None,
                vertex: VertexState {
                    module: &shader,
                    entry_point: Some("fullscreen"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(FragmentState {
                    module: &shader,
                    entry_point: Some(name),
                    compilation_options: PipelineCompilationOptions {
                        constants: &[("CURVE", curve as f64)],
                        ..Default::default()
                    },
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            device: device.clone(),
            scene: pipeline("scene_fs", FORMAT),
            present: pipeline("present", format),
            sampler: device.create_sampler(&SamplerDescriptor {
                mag_filter: FilterMode::Linear,
                min_filter: FilterMode::Linear,
                ..Default::default()
            }),
            uniforms: device.create_buffer(&BufferDescriptor {
                label: Some("Subphase frame"),
                size: size_of::<Uniforms>() as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            srgb: format.is_srgb(),
            history: None,
            flux_id: 0,
            ink: texture(
                device,
                [flux::W as u32, flux::H as u32],
                TextureUsages::COPY_DST,
            ),
            hud: texture(device, [hud::WIDTH, 64], TextureUsages::COPY_DST),
            labels: Default::default(),
        }
    }

    fn resize(&mut self, size: [u32; 2]) {
        let views = [(); 2].map(|_| {
            texture(&self.device, size, TextureUsages::RENDER_ATTACHMENT)
                .create_view(&Default::default())
        });
        let hud = self.hud.create_view(&Default::default());
        let ink = self.ink.create_view(&Default::default());
        let groups = |pipeline: &RenderPipeline, extra: &TextureView| {
            let layout = pipeline.get_bind_group_layout(0);
            [0, 1].map(|i| {
                self.device.create_bind_group(&BindGroupDescriptor {
                    label: Some("Subphase textures"),
                    layout: &layout,
                    entries: &[
                        BindGroupEntry {
                            binding: 0,
                            resource: self.uniforms.as_entire_binding(),
                        },
                        BindGroupEntry {
                            binding: 1,
                            resource: BindingResource::TextureView(&views[i]),
                        },
                        BindGroupEntry {
                            binding: 2,
                            resource: BindingResource::Sampler(&self.sampler),
                        },
                        BindGroupEntry {
                            binding: 3,
                            resource: BindingResource::TextureView(extra),
                        },
                    ],
                })
            })
        };
        self.history = Some(History {
            feedback: groups(&self.scene, &ink),
            present: groups(&self.present, &hud),
            views,
            size,
            next: 0,
        });
    }

    /// Encode one frame per submission. Two history targets prevent an
    /// attachment from being sampled while it is being written.
    pub fn draw(
        &mut self,
        queue: &Queue,
        encoder: &mut CommandEncoder,
        target: &TextureView,
        [width, height]: [u32; 2],
        f: Frame,
        hud: Option<[&str; 2]>,
    ) {
        if width == 0 || height == 0 {
            return;
        }
        let (w, h) = (width as f32, height as f32);
        let limit = if f.potato { 480. } else { 1920. };
        let scale = (limit / w).min(limit * 0.625 / h).min(1.);
        let size = [w, h].map(|v| (v * scale).round().max(1.) as u32);
        let reset = self.history.as_ref().is_none_or(|old| old.size != size);
        if reset {
            self.resize(size);
        }
        if let Some(lines) = hud
            && self.labels != lines
        {
            self.labels = lines.map(str::to_owned);
            let pixels = hud::paint(lines);
            queue.write_texture(
                self.hud.as_image_copy(),
                &pixels,
                TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(hud::WIDTH * 4),
                    rows_per_image: None,
                },
                self.hud.size(),
            );
        }
        if let Some(bytes) = &f.ink {
            queue.write_texture(
                self.ink.as_image_copy(),
                bytes,
                TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(flux::W as u32 * 4),
                    rows_per_image: None,
                },
                self.ink.size(),
            );
        }
        // Switching to a new simulation must not inherit the old trails.
        let feedback = !reset && self.flux_id == f.flux_id;
        self.flux_id = f.flux_id;
        let a = f.audio;
        let params = [
            [
                size[0] as f32,
                size[1] as f32,
                if f.ink.is_some() { -1. } else { f.scene as f32 },
                f.palette as f32,
            ],
            [f.time as f32, f.motion as f32, f.seed, f.change],
            [a.bass, a.body, a.air, a.kick],
            [
                a.drop,
                f.intensity as f32,
                feedback as u8 as f32,
                (f.dt * 60.).clamp(0.15, 4.),
            ],
            [w, h, self.srgb as u8 as f32, hud.is_some() as u8 as f32],
            [
                f.color_amount(),
                f.drop_age,
                (f.mode == crate::ColorMode::Bleed) as u8 as f32,
                f.potato as u8 as f32,
            ],
            f.groove,
            f.rig,
        ];
        let uniforms = Uniforms {
            params,
            rows: f.rows,
            wipe: f.wipe,
            padding: [0.; 3],
        };
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
        let history = self.history.as_mut().unwrap();
        let i = history.next;
        for (view, pipeline, bind) in [
            (&history.views[i], &self.scene, &history.feedback[1 - i]),
            (target, &self.present, &history.present[i]),
        ] {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::BLACK),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        }
        history.next = 1 - i;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaders_validate_without_a_gpu_and_match_the_host_uniforms() {
        let module = naga::front::wgsl::parse_str(SHADER)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::default(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
        let params = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("Params"))
            .unwrap();
        let naga::TypeInner::Struct { span, .. } = params.1.inner else {
            panic!("expected Params struct")
        };
        assert_eq!(span as usize, size_of::<Uniforms>());
    }
}
