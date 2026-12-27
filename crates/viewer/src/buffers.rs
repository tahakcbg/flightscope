use std::fmt;
use std::ops::Range;
use std::sync::OnceLock;

use eframe::wgpu;
use flightscope_core::{Cancelled, Channel, Flight, JobControl, parallel};

use crate::detail::Vertex;
use crate::route::{Geometry, Route};
use crate::scene::{Coloring, SceneView};

pub const VERTEX_BYTES: u64 = size_of::<Vertex>() as u64;
const PAGE: usize = 1 << 20;
const TASK_VERTICES: usize = 1 << 14;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfMemory;

impl std::error::Error for OutOfMemory {}

impl fmt::Display for OutOfMemory {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("The route does not fit in the memory of this GPU.")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum UploadError {
    Cancelled,
    OutOfMemory,
}

impl From<Cancelled> for UploadError {
    fn from(_: Cancelled) -> Self {
        Self::Cancelled
    }
}

/// Everything the GPU keeps of one route.
#[derive(Debug)]
pub struct RouteBuffers {
    pub lines: Vec<Vertices>,
    pub marks: Vec<Vertices>,
    trail: OnceLock<Option<Trail>>,
    speeds: OnceLock<Option<Vertices>>,
}

/// The line in order of time, of which any interval is a range of vertices.
#[derive(Debug)]
pub struct Trail {
    samples: Vec<u32>,
    pub vertices: Vertices,
    pub error: f32,
}

impl Trail {
    /// The vertices from the last one at or before a sample to the first one after another.
    pub fn between(&self, first: u32, last: u32) -> Range<u32> {
        let start = self.samples.partition_point(|&sample| sample <= first);
        let end = self.samples.partition_point(|&sample| sample <= last);
        start.saturating_sub(1) as u32..end as u32
    }
}

impl RouteBuffers {
    pub fn upload(
        device: &wgpu::Device,
        flight: &Flight,
        route: &Route,
        geometry: &Geometry,
        control: &JobControl,
    ) -> Result<Self, UploadError> {
        let copy = |label, vertices: &Vec<Vertex>| {
            Vertices::upload(
                device,
                label,
                vertices.len(),
                |index| bytemuck::cast::<Vertex, [u8; 16]>(vertices[index]),
                control,
            )
        };
        let mut lines = Vec::new();
        if route.has_lines() {
            let (count, vertex) = route.every_vertex(flight);
            let bytes = |index| bytemuck::cast::<Vertex, [u8; 16]>(vertex(index));
            lines.push(Vertices::upload(device, "route", count, bytes, control)?);
            for level in &geometry.lines {
                lines.push(copy("route detail", level)?);
            }
        }
        let marks = geometry.marks.iter().map(|level| copy("marks", level));
        Ok(Self {
            lines,
            marks: marks.collect::<Result<_, _>>()?,
            trail: OnceLock::new(),
            speeds: OnceLock::new(),
        })
    }

    /// Makes what only some views need, the first time one of them is drawn.
    pub fn prepare(&self, device: &wgpu::Device, flight: &Flight, route: &Route, view: &SceneView) {
        let control = JobControl::default();
        if view.selection.is_some() {
            self.trail.get_or_init(|| {
                let (vertices, error) = route.trail(flight);
                let bytes = |index: usize| bytemuck::cast::<Vertex, [u8; 16]>(vertices[index]);
                Some(Trail {
                    vertices: Vertices::upload(device, "trail", vertices.len(), bytes, &control)
                        .ok()?,
                    samples: vertices.iter().map(|vertex| vertex[3] >> 1).collect(),
                    error,
                })
            });
        }
        if view.coloring == Coloring::Speed && route.has_lines() {
            self.speeds.get_or_init(|| {
                let speeds = flight.log().channel(Channel::Speed);
                let (count, vertex) = route.every_vertex(flight);
                let bytes = |index| {
                    let sample = vertex(index)[3] >> 1;
                    (speeds[sample as usize] as f32).to_ne_bytes()
                };
                Vertices::upload(device, "speeds", count, bytes, &control).ok()
            });
        }
    }

    pub fn trail(&self) -> Option<&Trail> {
        self.trail.get()?.as_ref()
    }

    /// The speed at every vertex of the line at full detail.
    pub fn speeds(&self) -> Option<&Vertices> {
        self.speeds.get()?.as_ref()
    }

    pub fn size(&self) -> u64 {
        self.lines
            .iter()
            .chain(&self.marks)
            .map(Vertices::size)
            .sum()
    }
}

/// Vertices in buffers of a fixed size, so their number is not limited by the largest buffer.
/// Every page also holds the first vertex of the next one, where a line continues.
#[derive(Debug)]
pub struct Vertices {
    pages: Vec<wgpu::Buffer>,
    len: u32,
    stride: u64,
}

impl Vertices {
    /// Only fills mapped memory, because a submission from a worker makes wgpu fail if the window
    /// is being resized. The copy to the GPU goes along with the next frame.
    fn upload<const STRIDE: usize>(
        device: &wgpu::Device,
        label: &str,
        len: usize,
        vertex: impl Fn(usize) -> [u8; STRIDE] + Sync,
        control: &JobControl,
    ) -> Result<Self, UploadError> {
        let total = u32::try_from(len).map_err(|_| UploadError::OutOfMemory)?;
        let mut pages = Vec::with_capacity(len.div_ceil(PAGE));
        for start in (0..len).step_by(PAGE) {
            control.checkpoint()?;
            let size = (len - start).min(PAGE + 1);
            let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
            let page = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (size * STRIDE) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: true,
            });
            if pollster::block_on(memory.pop()).is_some() {
                return Err(UploadError::OutOfMemory);
            }
            let written = parallel::map(
                (0..size).step_by(TASK_VERTICES).collect(),
                || (),
                |(), first| {
                    let vertices = first..size.min(first + TASK_VERTICES);
                    let bytes = [vertices.start, vertices.end].map(|at| (at * STRIDE) as u64);
                    let mut mapped = page.get_mapped_range_mut(bytes[0]..bytes[1])?;
                    let (places, _) = mapped.slice(..).into_chunks();
                    places.write_iter(vertices.map(|index| vertex(start + index)));
                    Ok::<_, wgpu::MapRangeError>(())
                },
            );
            if written.iter().any(Result::is_err) {
                return Err(UploadError::OutOfMemory);
            }
            page.unmap();
            pages.push(page);
        }
        Ok(Self {
            pages,
            len: total,
            stride: STRIDE as u64,
        })
    }

    pub fn len(&self) -> u32 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn size(&self) -> u64 {
        self.pages.iter().map(wgpu::Buffer::size).sum()
    }

    /// Draws one instance for every vertex in a range, or for every pair of neighbours. A second
    /// buffer of the same length can add to each vertex.
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        vertices: Range<u32>,
        as_pairs: bool,
        more: Option<&Self>,
    ) {
        let end = vertices
            .end
            .min(self.len - u32::from(as_pairs).min(self.len));
        let mut start = vertices.start;
        while start < end {
            let page = start as usize / PAGE;
            let base = (page * PAGE) as u32;
            let stop = end.min(base + PAGE as u32);
            let mut slot = 0;
            for buffers in [Some(self), more].into_iter().flatten() {
                for vertex in 0..=u64::from(as_pairs) {
                    let bytes = buffers.pages[page].slice(vertex * buffers.stride..);
                    pass.set_vertex_buffer(slot, bytes);
                    slot += 1;
                }
            }
            pass.draw(0..4, start - base..stop - base);
            start = stop;
        }
    }
}
