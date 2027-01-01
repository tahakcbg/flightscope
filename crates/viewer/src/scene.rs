use eframe::egui::{Color32, TextureId};
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use glam::{DVec3, Vec2, Vec3};

use crate::buffers::{RouteBuffers, VERTEX_BYTES};
use crate::camera::{Camera, Projection};
use crate::route::{Layer, Route};
use crate::theme;

const SAMPLES: u32 = 4;
const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const CROWDED_MARKS: usize = 48;
const LINE_WIDTH: f32 = 2.4;
const MARK_RADIUS: f32 = 6.0;
const CROWDED_MARK_RADIUS: f32 = 2.5;
const MARGIN: f32 = MARK_RADIUS + 2.0;
const UNNOTICED_PIXELS: f32 = 0.25;

/// Half a pixel, which antialiasing already hides.
pub const PIXEL_ERROR: f32 = 0.5;
const UNIFORM_ROWS: usize = 23;
const DOT_RADIUS: f32 = 3.0;
const CROWDED_DOT_RADIUS: f32 = 1.5;
const CROWDED_DOT_OPACITY: f32 = 0.3;
const CASING_WIDTH: f32 = 8.0;

/// Colouring by speed draws every sample, because the shorter versions of the line leave out
/// samples whose speed differs.
pub const MAX_SPEED_SAMPLES: usize = 2_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Coloring {
    #[default]
    Flown,
    Altitude,
    Speed,
}

/// A point on the route and the last sample at or before it.
pub type Place = (u32, Vec3);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneView {
    pub camera: Camera,
    pub size: [u32; 2],
    pub pixels_per_point: f32,
    /// The last sample at or before the cursor, and where the aircraft is.
    pub played: u32,
    pub playhead: Vec3,
    pub grid_step: f64,
    /// How far simplification may move anything on screen. Zero draws every sample.
    pub pixel_error: f32,
    pub selection: Option<[Place; 2]>,
    pub coloring: Coloring,
    /// The altitudes above the scene's centre, or the speeds, at the ends of the colour scale.
    pub scale: [f32; 2],
}

impl SceneView {
    fn viewport(&self) -> Vec2 {
        Vec2::new(self.size[0] as f32, self.size[1] as f32)
    }

    fn looks_like(&self, other: &Self, route: &Route) -> bool {
        let moved = Self {
            played: other.played,
            playhead: other.playhead,
            ..*self
        };
        moved == *other
            && (self == other || {
                let lens = self.camera.lens(self.viewport());
                let from = (self.played, self.playhead);
                route
                    .pixels_between(&lens, from, (other.played, other.playhead))
                    .is_some_and(|pixels| pixels < UNNOTICED_PIXELS)
            })
    }
}

struct Targets {
    size: [u32; 2],
    multisampled: wgpu::TextureView,
    depth: wgpu::TextureView,
    resolved: wgpu::Texture,
    resolved_view: wgpu::TextureView,
}

struct Layers {
    uniforms: wgpu::Buffer,
    bindings: wgpu::BindGroup,
    floor: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    casing: wgpu::RenderPipeline,
    route: wgpu::RenderPipeline,
    speed: wgpu::RenderPipeline,
    marks: wgpu::RenderPipeline,
}

pub struct SceneRenderer {
    layers: Layers,
    targets: Option<Targets>,
    texture: Option<TextureId>,
    drawn: Option<SceneView>,
}

impl SceneRenderer {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            layers: Layers::new(device),
            targets: None,
            texture: None,
            drawn: None,
        }
    }

    /// Has to be called when the next route is a different one.
    pub fn invalidate(&mut self) {
        self.drawn = None;
    }

    pub fn show(
        &mut self,
        state: &RenderState,
        route: &Route,
        buffers: &RouteBuffers,
        view: &SceneView,
    ) -> TextureId {
        let device = &state.device;
        if !self
            .drawn
            .is_some_and(|drawn| drawn.looks_like(view, route))
        {
            let resized = self.prepare_targets(device, view.size);
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("trajectory"),
            });
            self.encode(&state.queue, &mut encoder, route, buffers, view);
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
        buffers: &RouteBuffers,
        view: &SceneView,
    ) {
        let Some(targets) = &self.targets else {
            return;
        };
        let rows = uniform_rows(route, view);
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
        let lens = view.camera.lens(view.viewport());
        let margin = MARGIN * view.pixels_per_point;
        let visible = |layer, error| route.visible(layer, &lens, margin, error);
        if let (Some([from, to]), Some(trail)) = (view.selection, buffers.trail()) {
            pass.set_pipeline(&self.layers.casing);
            if route.hidden_error(&lens) >= trail.error {
                let range = trail.between(from.0, to.0);
                trail.vertices.draw(&mut pass, range, true, None);
            } else {
                for run in visible(Layer::Laps, view.pixel_error) {
                    buffers.lines[run.detail].draw(&mut pass, run.vertices, true, None);
                }
            }
        }
        if let (Coloring::Speed, Some(speeds)) = (view.coloring, buffers.speeds()) {
            pass.set_pipeline(&self.layers.speed);
            for run in visible(Layer::Line, 0.0) {
                buffers.lines[0].draw(&mut pass, run.vertices, true, Some(speeds));
            }
        } else {
            pass.set_pipeline(&self.layers.route);
            for run in visible(Layer::Line, view.pixel_error) {
                buffers.lines[run.detail].draw(&mut pass, run.vertices, true, None);
            }
        }
        pass.set_pipeline(&self.layers.shadow);
        for run in visible(Layer::Shadow, view.pixel_error) {
            buffers.lines[run.detail].draw(&mut pass, run.vertices, true, None);
        }
        pass.set_pipeline(&self.layers.marks);
        for run in visible(Layer::Marks, view.pixel_error) {
            buffers.marks[run.detail].draw(&mut pass, run.vertices, false, None);
        }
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
        // Both are discarded after the resolve, so tiled GPUs need no memory for them.
        let transient = attachment | wgpu::TextureUsages::TRANSIENT_ATTACHMENT;
        let resolved = texture(
            "trajectory resolved",
            COLOR,
            1,
            attachment | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
        );
        let view = |texture: &wgpu::Texture| texture.create_view(&Default::default());
        Self {
            size,
            multisampled: view(&texture("trajectory color", COLOR, SAMPLES, transient)),
            depth: view(&texture("trajectory depth", DEPTH, SAMPLES, transient)),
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
            size: size_of::<[[f32; 4]; UNIFORM_ROWS]>() as u64,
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
            casing: pipeline(PipelineSpec {
                label: "selected interval",
                constants: &[("CASING", 1.0)],
                depth: BACKDROP,
                ..line
            }),
            route: pipeline(line),
            speed: pipeline(PipelineSpec {
                label: "route by speed",
                vertex: "speed_vertex",
                vertex_slots: 4,
                ..line
            }),
            marks: pipeline(PipelineSpec {
                label: "marks",
                vertex: "mark_vertex",
                fragment: "mark_fragment",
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
        fn slot(
            array_stride: u64,
            attributes: &[wgpu::VertexAttribute],
        ) -> Option<wgpu::VertexBufferLayout<'_>> {
            Some(wgpu::VertexBufferLayout {
                array_stride,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes,
            })
        }
        let first = wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32];
        let second = wgpu::vertex_attr_array![2 => Float32x3, 3 => Uint32];
        let first_speed = wgpu::vertex_attr_array![4 => Float32];
        let second_speed = wgpu::vertex_attr_array![5 => Float32];
        let slots = [
            slot(VERTEX_BYTES, &first),
            slot(VERTEX_BYTES, &second),
            slot(4, &first_speed),
            slot(4, &second_speed),
        ];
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

fn uniform_rows(route: &Route, view: &SceneView) -> [[f32; 4]; UNIFORM_ROWS] {
    let size = view.viewport();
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
    let mark_radius = if route.is_sparse() {
        0.0
    } else if route.mark_count() > CROWDED_MARKS {
        CROWDED_MARK_RADIUS
    } else {
        MARK_RADIUS
    };
    // Crowded dots are small and let each other through, so that a dense place looks denser.
    let (dot_radius, dot_opacity) = if route.is_sparse() {
        let pixels = route.spacing() / view.camera.world_per_pixel(distance, size);
        let room = (pixels / view.pixels_per_point / 10.0).clamp(0.0, 1.0);
        (
            CROWDED_DOT_RADIUS + (DOT_RADIUS - CROWDED_DOT_RADIUS) * room,
            CROWDED_DOT_OPACITY + (1.0 - CROWDED_DOT_OPACITY) * room,
        )
    } else {
        (DOT_RADIUS, 1.0)
    };
    let [from, to] = view.selection.unwrap_or_default();
    let place = |(sample, point): Place| point.extend(f32::from_bits(sample)).to_array();
    let [low, high] = view.scale;
    let ramp = theme::RAMP;
    let coloring = match view.coloring {
        Coloring::Flown => 0,
        Coloring::Altitude => 1,
        Coloring::Speed => 2,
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
            LINE_WIDTH * view.pixels_per_point,
            mark_radius * view.pixels_per_point,
        ],
        [grid_min.z, view.grid_step as f32, fade_near, fade_far],
        [grid_min.x, grid_min.y, grid_max.x, grid_max.y],
        [
            phase.x,
            phase.y,
            dot_radius * view.pixels_per_point,
            CASING_WIDTH * view.pixels_per_point,
        ],
        place((view.played, view.playhead)),
        color(theme::CANVAS),
        color(theme::ROUTE),
        color(theme::ROUTE_AHEAD),
        color(theme::SHADOW),
        color(theme::GRID),
        color(theme::GRID_MAJOR),
        color(theme::GAP),
        color(theme::CASING),
        place(from),
        place(to),
        color(ramp[0]),
        color(ramp[1]),
        color(ramp[2]),
        [
            low,
            high.max(low + 1e-3),
            f32::from_bits(coloring),
            dot_opacity,
        ],
    ]
}
