use std::fmt;
use std::ops::Range;

use eframe::wgpu;
use flightscope_core::{Cancelled, Flight, JobControl, parallel};

use crate::detail::Vertex;
use crate::route::{Geometry, Route};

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
                |index| vertices[index],
                control,
            )
        };
        let mut lines = Vec::new();
        if route.has_lines() {
            let (count, vertex) = route.every_vertex(flight);
            lines.push(Vertices::upload(device, "route", count, vertex, control)?);
            for level in &geometry.lines {
                lines.push(copy("route detail", level)?);
            }
        }
        let marks = geometry.marks.iter().map(|level| copy("marks", level));
        Ok(Self {
            lines,
            marks: marks.collect::<Result<_, _>>()?,
        })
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
}

impl Vertices {
    /// Only fills mapped memory, because a submission from a worker makes wgpu fail if the window
    /// is being resized. The copy to the GPU goes along with the next frame.
    fn upload(
        device: &wgpu::Device,
        label: &str,
        len: usize,
        vertex: impl Fn(usize) -> Vertex + Sync,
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
                size: size as u64 * VERTEX_BYTES,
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
                    let bytes = [vertices.start, vertices.end].map(|at| at as u64 * VERTEX_BYTES);
                    let mut mapped = page.get_mapped_range_mut(bytes[0]..bytes[1])?;
                    let (places, _) = mapped.slice(..).into_chunks();
                    let vertices = vertices.map(|index| vertex(start + index));
                    places.write_iter(vertices.map(bytemuck::cast::<Vertex, [u8; 16]>));
                    Ok::<_, wgpu::MapRangeError>(())
                },
            );
            if written.iter().any(Result::is_err) {
                return Err(UploadError::OutOfMemory);
            }
            page.unmap();
            pages.push(page);
        }
        Ok(Self { pages, len: total })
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

    /// Draws one instance for every vertex in a range, or for every pair of neighbours.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, vertices: Range<u32>, as_pairs: bool) {
        let end = vertices.end.min(self.len - u32::from(as_pairs));
        let mut start = vertices.start;
        while start < end {
            let page = start as usize / PAGE;
            let base = (page * PAGE) as u32;
            let stop = end.min(base + PAGE as u32);
            let buffer = &self.pages[page];
            pass.set_vertex_buffer(0, buffer.slice(..));
            if as_pairs {
                pass.set_vertex_buffer(1, buffer.slice(VERTEX_BYTES..));
            }
            pass.draw(0..4, start - base..stop - base);
            start = stop;
        }
    }
}
