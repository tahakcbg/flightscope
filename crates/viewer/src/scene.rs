use std::fmt;

use eframe::egui::{Color32, TextureId};
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use glam::{DVec3, Vec2};

use crate::camera::{Camera, Projection};
use crate::detail::Progress;
use crate::route::Route;
use crate::theme;

const SAMPLES: u32 = 4;
const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const POINT_BYTES: u64 = size_of::<[f32; 4]>() as u64;
const CROWDED_MARKERS: usize = 48;
const UNIFORM_ROWS: usize = 15;

#[derive(Debug, PartialEq, Eq)]
pub struct RouteTooLarge {
    pub samples: usize,
    pub limit: u64,
}

impl std::error::Error for RouteTooLarge {}

impl fmt::Display for RouteTooLarge {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "The route has {} samples and this GPU accepts {} in one buffer.",
            self.samples, self.limit
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneView {
    pub camera: Camera,
    pub size: [u32; 2],
    pub pixels_per_point: f32,
    pub played: u32,
    pub grid_step: f64,
}

struct Targets {
    size: [u32; 2],
    multisampled: wgpu::TextureView,
    depth: wgpu::TextureView,
    resolved: wgpu::Texture,
    resolved_view: wgpu::TextureView,
}

struct PointBuffer {
    label: &'static str,
    buffer: Option<wgpu::Buffer>,
    len: u32,
}

struct Layers {
    uniforms: wgpu::Buffer,
    bindings: wgpu::BindGroup,
    floor: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    route: wgpu::RenderPipeline,
    markers: wgpu::RenderPipeline,
}

pub struct SceneRenderer {
    layers: Layers,
    points: PointBuffer,
    details: Vec<PointBuffer>,
    marks: PointBuffer,
    targets: Option<Targets>,
    texture: Option<TextureId>,
    drawn: Option<SceneView>,
}

impl SceneRenderer {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            layers: Layers::new(device),
            points: PointBuffer::new("route points"),
            details: Vec::new(),
            marks: PointBuffer::new("route markers"),
            targets: None,
            texture: None,
            drawn: None,
        }
    }

    pub fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        route: &Route,
    ) -> Result<(), RouteTooLarge> {
        self.drawn = None;
        self.points.len = 0;
        self.marks.len = 0;
        self.points.write(device, queue, route.points())?;
        self.details
            .resize_with(route.details().len(), || PointBuffer::new("route detail"));
        for (buffer, detail) in self.details.iter_mut().zip(route.details()) {
            buffer.write(device, queue, &detail.points)?;
        }
        self.marks.write(device, queue, route.markers())
    }

    pub fn show(&mut self, state: &RenderState, route: &Route, view: &SceneView) -> TextureId {
        let device = &state.device;
        if self.drawn.as_ref() != Some(view) {
            let resized = self.prepare_targets(device, view.size);
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("trajectory"),
            });
            self.encode(&state.queue, &mut encoder, route, view);
            state.queue.submit([encoder.finish()]);
            self.drawn = Some(*view);
            if resized && let (Some(id), Some(targets)) = (self.texture, &self.targets) {
                state
                    .renderer
                    .write()
                    .update_egui_texture_from_wgpu_texture(
                        device,
                        &targets.resolved_view,
                        wgpu::FilterMode::Nearest,
                        id,
                    );
            }
        }
        match (self.texture, &self.targets) {
            (Some(id), _) => id,
            (None, Some(targets)) => {
                let id = state.renderer.write().register_native_texture(
                    device,
                    &targets.resolved_view,
                    wgpu::FilterMode::Nearest,
                );
                self.texture = Some(id);
                id
            }
            (None, None) => TextureId::default(),
        }
    }

    pub fn target(&self) -> Option<&wgpu::Texture> {
        self.targets.as_ref().map(|targets| &targets.resolved)
    }

    pub fn prepare_targets(&mut self, device: &wgpu::Device, size: [u32; 2]) -> bool {
        if self
            .targets
            .as_ref()
            .is_some_and(|targets| targets.size == size)
        {
            return false;
        }
        self.targets = Some(Targets::new(device, size));
        true
    }

    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        route: &Route,
        view: &SceneView,
    ) {
        let Some(targets) = &self.targets else {
            return;
        };
        let size = Vec2::new(view.size[0] as f32, view.size[1] as f32);
        let level = route.coarsest_faithful(&view.camera, size);
        let (points, progress) = match level {
            Some(level) => (
                &self.details[level],
                route.details()[level].progress(route.points(), view.played),
            ),
            None => (
                &self.points,
                Progress {
                    segments: view.played,
                    share: 0.0,
                },
            ),
        };
        let rows = uniform_rows(route, view, progress);
        queue.write_buffer(&self.layers.uniforms, 0, bytemuck::cast_slice(&rows));
        let [red, green, blue, _] = theme::CANVAS.to_normalized_gamma_f32().map(f64::from);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("trajectory"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &targets.multisampled,
                depth_slice: None,
                resolve_target: Some(&targets.resolved_view),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: red,
                        g: green,
                        b: blue,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &targets.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.layers.bindings, &[]);
        pass.set_pipeline(&self.layers.floor);
        pass.draw(0..4, 0..1);
        if let Some(buffer) = &points.buffer
            && points.len > 1
        {
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.set_vertex_buffer(1, buffer.slice(POINT_BYTES..));
            for layer in [&self.layers.route, &self.layers.shadow] {
                pass.set_pipeline(layer);
                pass.draw(0..4, 0..points.len - 1);
            }
        }
        if let Some(buffer) = &self.marks.buffer
            && self.marks.len > 0
        {
            pass.set_pipeline(&self.layers.markers);
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..4, 0..self.marks.len);
        }
    }
}

impl PointBuffer {
    fn new(label: &'static str) -> Self {
        Self {
            label,
            buffer: None,
            len: 0,
        }
    }

    fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        points: &[[f32; 4]],
    ) -> Result<(), RouteTooLarge> {
        let bytes: &[u8] = bytemuck::cast_slice(points);
        let needed = bytes.len() as u64;
        let limit = device.limits().max_buffer_size;
        let too_large = || RouteTooLarge {
            samples: points.len(),
            limit: limit / POINT_BYTES,
        };
        if needed > limit {
            return Err(too_large());
        }
        let len = u32::try_from(points.len()).map_err(|_| too_large())?;
        if needed == 0 {
            self.buffer = None;
            self.len = 0;
            return Ok(());
        }
        let reusable = self
            .buffer
            .take()
            .filter(|buffer| (needed..=needed.saturating_mul(4)).contains(&buffer.size()));
        let buffer = reusable.unwrap_or_else(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size: needed,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        queue.write_buffer(&buffer, 0, bytes);
        self.buffer = Some(buffer);
        self.len = len;
        Ok(())
    }
}

impl Targets {
    fn new(device: &wgpu::Device, size: [u32; 2]) -> Self {
        let texture = |label, format, sample_count, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let resolved = texture(
            "trajectory resolved",
            COLOR,
            1,
            attachment | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        );
        let view = |texture: &wgpu::Texture| texture.create_view(&Default::default());
        Self {
            size,
            multisampled: view(&texture("trajectory color", COLOR, SAMPLES, attachment)),
            depth: view(&texture("trajectory depth", DEPTH, SAMPLES, attachment)),
            resolved_view: view(&resolved),
            resolved,
        }
    }
}

impl Layers {
    fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("scene.wgsl"));
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("trajectory uniforms"),
            size: UNIFORM_ROWS as u64 * POINT_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("trajectory"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("trajectory"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("trajectory"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |spec: PipelineSpec<'_>| spec.build(device, &shader, &pipeline_layout);
        let line = PipelineSpec {
            label: "route",
            vertex: "line_vertex",
            fragment: "line_fragment",
            vertex_slots: 2,
            constants: &[],
            blend: false,
            depth: FIRST_WINS,
        };
        Self {
            uniforms,
            bindings,
            floor: pipeline(PipelineSpec {
                label: "floor",
                vertex: "floor_vertex",
                fragment: "floor_fragment",
                vertex_slots: 0,
                constants: &[],
                blend: true,
                depth: BACKDROP,
            }),
            shadow: pipeline(PipelineSpec {
                label: "route shadow",
                constants: &[("FLATTEN", 1.0)],
                ..line
            }),
            route: pipeline(line),
            markers: pipeline(PipelineSpec {
                label: "markers",
                vertex: "marker_vertex",
                fragment: "marker_fragment",
                vertex_slots: 1,
                constants: &[],
                blend: true,
                depth: ON_TOP,
            }),
        }
    }
}

#[derive(Clone, Copy)]
struct PipelineSpec<'a> {
    label: &'a str,
    vertex: &'a str,
    fragment: &'a str,
    vertex_slots: usize,
    constants: &'a [(&'a str, f64)],
    blend: bool,
    depth: DepthRule,
}

#[derive(Clone, Copy)]
struct DepthRule {
    write: bool,
    compare: wgpu::CompareFunction,
}

const FIRST_WINS: DepthRule = DepthRule {
    write: true,
    compare: wgpu::CompareFunction::Less,
};
const BACKDROP: DepthRule = DepthRule {
    write: false,
    compare: wgpu::CompareFunction::LessEqual,
};
const ON_TOP: DepthRule = DepthRule {
    write: false,
    compare: wgpu::CompareFunction::Always,
};

impl PipelineSpec<'_> {
    fn build(
        self,
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
    ) -> wgpu::RenderPipeline {
        let slot = |attributes| {
            Some(wgpu::VertexBufferLayout {
                array_stride: POINT_BYTES,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes,
            })
        };
        let first = wgpu::vertex_attr_array![0 => Float32x4];
        let second = wgpu::vertex_attr_array![1 => Float32x4];
        let slots = [slot(&first), slot(&second)];
        let options = wgpu::PipelineCompilationOptions {
            constants: self.constants,
            ..Default::default()
        };
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(self.label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some(self.vertex),
                compilation_options: options.clone(),
                buffers: &slots[..self.vertex_slots],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(self.depth.write),
                depth_compare: Some(self.depth.compare),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: SAMPLES,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(self.fragment),
                compilation_options: options,
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR,
                    blend: self.blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }
}

fn uniform_rows(route: &Route, view: &SceneView, progress: Progress) -> [[f32; 4]; UNIFORM_ROWS] {
    let size = Vec2::new(view.size[0] as f32, view.size[1] as f32);
    let matrix = view.camera.view_projection(size).to_cols_array_2d();
    let floor = route.floor();
    let grid_min = route.local(floor.min);
    let grid_max = route.local(floor.max);
    let period = view.grid_step * 5.0;
    let phase = route.origin().rem_euclid(DVec3::splat(period)).as_vec3();
    let distance = view.camera.distance();
    let reach = route.half_extent().length().max(1.0);
    let (fade_near, fade_far) = match view.camera.projection() {
        Projection::Perspective => (distance - reach * 0.6, distance + reach * 1.6),
        Projection::Orthographic => (f32::MAX * 0.25, f32::MAX * 0.5),
    };
    let marker_radius = if route.markers().len() > CROWDED_MARKERS {
        2.5
    } else {
        6.0
    };
    let color = |color: Color32| color.to_normalized_gamma_f32();
    [
        matrix[0],
        matrix[1],
        matrix[2],
        matrix[3],
        [
            size.x,
            size.y,
            2.4 * view.pixels_per_point,
            f32::from_bits(progress.segments),
        ],
        [grid_min.z, view.grid_step as f32, fade_near, fade_far],
        [grid_min.x, grid_min.y, grid_max.x, grid_max.y],
        [
            phase.x,
            phase.y,
            marker_radius * view.pixels_per_point,
            progress.share,
        ],
        color(theme::CANVAS),
        color(theme::ROUTE),
        color(theme::ROUTE_AHEAD),
        color(theme::SHADOW),
        color(theme::GRID),
        color(theme::GRID_MAJOR),
        color(theme::GAP),
    ]
}
