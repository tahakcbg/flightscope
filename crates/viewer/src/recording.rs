use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use eframe::wgpu;
use flightscope_core::{
    Cancelled, Channel, DEMO_FLIGHT, Estimate, Flight, FlightLog, GapThreshold, ImportError,
    JobControl, Playback, Pyramid, SAMPLE_FLIGHT, Sample, TimeWindow, import, open, visible_range,
};

use glam::{DVec3, Vec2};

use crate::buffers::{OutOfMemory, RouteBuffers, UploadError};
use crate::camera::{Camera, Side};
use crate::route::{Geometry, Route};
use crate::scene::{Coloring, MAX_SPEED_SAMPLES, Place};
use crate::time_axis::full_window;

/// Where a recording comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Demo,
    Sample,
    File(PathBuf),
}

impl Source {
    pub fn name(&self) -> String {
        match self {
            Self::Demo => "Demo flight".to_owned(),
            Self::Sample => "Sample flight".to_owned(),
            Self::File(path) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                name.to_string_lossy().into_owned()
            }
        }
    }

    pub fn is_synthetic(&self) -> bool {
        !matches!(self, Self::File(_))
    }

    pub fn total_bytes(&self) -> Option<u64> {
        match self {
            Self::File(path) => fs::metadata(path).ok().map(|metadata| metadata.len()),
            Self::Demo | Self::Sample => None,
        }
    }

    fn read(&self, control: &JobControl) -> Result<FlightLog, ImportError> {
        match self {
            Self::Demo => import(DEMO_FLIGHT, control),
            Self::Sample => import(SAMPLE_FLIGHT, control),
            Self::File(path) => open(path, control),
        }
    }
}

#[derive(Debug)]
pub struct Recording {
    pub source: Source,
    pub flight: Flight,
    pub route: Route,
    /// Nothing if there is no GPU to draw with.
    pub buffers: Option<Result<RouteBuffers, OutOfMemory>>,
    altitude: Arc<Pyramid>,
    speed: Arc<Pyramid>,
}

impl Recording {
    pub fn load(
        source: Source,
        threshold: GapThreshold,
        device: Option<&wgpu::Device>,
        control: &JobControl,
    ) -> Result<Self, ImportError> {
        let log = source.read(control)?;
        Ok(Self::new(source, log, threshold, device, control)?)
    }

    fn new(
        source: Source,
        log: FlightLog,
        threshold: GapThreshold,
        device: Option<&wgpu::Device>,
        control: &JobControl,
    ) -> Result<Self, Cancelled> {
        let altitude = Arc::new(Pyramid::new(log.channel(Channel::Altitude)));
        let speed = Arc::new(Pyramid::new(log.channel(Channel::Speed)));
        control.checkpoint()?;
        let flight = Flight::new(Arc::new(log), threshold);
        control.checkpoint()?;
        let (route, geometry) = Route::new(&flight, control)?;
        Ok(Self {
            source,
            buffers: upload(device, &flight, &route, &geometry, control)?,
            route,
            flight,
            altitude,
            speed,
        })
    }

    pub fn with_threshold(
        &self,
        threshold: GapThreshold,
        device: Option<&wgpu::Device>,
        control: &JobControl,
    ) -> Result<Self, Cancelled> {
        let flight = Flight::new(Arc::clone(self.flight.log()), threshold);
        control.checkpoint()?;
        let (route, geometry) = self.route.with_gaps_of(&flight, control)?;
        Ok(Self {
            source: self.source.clone(),
            buffers: upload(device, &flight, &route, &geometry, control)?,
            route,
            flight,
            altitude: Arc::clone(&self.altitude),
            speed: Arc::clone(&self.speed),
        })
    }

    pub fn log(&self) -> &FlightLog {
        self.flight.log()
    }

    /// The values at both ends of the colour scale.
    /// Why the route cannot show these colours, if it cannot.
    pub fn refusal(&self, coloring: Coloring) -> Option<&'static str> {
        if coloring != Coloring::Speed {
            None
        } else if self.route.is_sparse() || !self.route.has_lines() {
            Some("Needs samples that are connected")
        } else if self.route.len() > MAX_SPEED_SAMPLES {
            Some("Only for recordings of up to 2,000,000 samples")
        } else {
            None
        }
    }

    pub fn scale(&self, coloring: Coloring) -> [f64; 2] {
        let plot = match coloring {
            Coloring::Flown | Coloring::Altitude => Plot::Altitude,
            Coloring::Speed => Plot::Speed,
        };
        let values = self.log().channel(plot.channel());
        let window = full_window(self.log().bounds().unwrap_or_default());
        visible_range(&self.flight, values, self.pyramid(plot), window)
            .map_or([0.0, 1.0], |(low, high)| [low, high])
    }

    pub fn pyramid(&self, plot: Plot) -> &Pyramid {
        match plot {
            Plot::Altitude => &self.altitude,
            Plot::Speed => &self.speed,
        }
    }
}

fn upload(
    device: Option<&wgpu::Device>,
    flight: &Flight,
    route: &Route,
    geometry: &Geometry,
    control: &JobControl,
) -> Result<Option<Result<RouteBuffers, OutOfMemory>>, Cancelled> {
    let Some(device) = device else {
        return Ok(None);
    };
    match RouteBuffers::upload(device, flight, route, geometry, control) {
        Ok(buffers) => Ok(Some(Ok(buffers))),
        Err(UploadError::OutOfMemory) => Ok(Some(Err(OutOfMemory))),
        Err(UploadError::Cancelled) => Err(Cancelled),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plot {
    Altitude,
    Speed,
}

impl Plot {
    pub const fn channel(self) -> Channel {
        match self {
            Self::Altitude => Channel::Altitude,
            Self::Speed => Channel::Speed,
        }
    }

    pub const fn value(self, sample: &Sample) -> f64 {
        match self {
            Self::Altitude => sample.altitude_m,
            Self::Speed => sample.speed_mps,
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Altitude => "Altitude",
            Self::Speed => "Horizontal speed",
        }
    }

    pub const fn unit(self) -> &'static str {
        match self {
            Self::Altitude => "m",
            Self::Speed => "m/s",
        }
    }
}

#[derive(Debug)]
pub struct Session {
    pub recording: Arc<Recording>,
    pub generation: u64,
    pub first_ms: i64,
    pub last_ms: i64,
    pub playback: Playback,
    pub full: TimeWindow,
    pub window: TimeWindow,
    pub selection: Option<(i64, i64)>,
    pub selection_anchor: Option<i64>,
    pub hover_ms: Option<i64>,
    pub camera: Camera,
    coloring: Coloring,
    preset: Option<Preset>,
    viewport: Vec2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Overview,
    TopDown,
    From(Side),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraMove {
    Orbit { yaw: f32, pitch: f32 },
    Pan(Vec2),
    Zoom(f32),
}

impl Session {
    pub fn new(recording: Recording, generation: u64) -> Self {
        let bounds = recording.log().bounds().unwrap_or((0, 0));
        let full = full_window(bounds);
        let viewport = Vec2::new(16.0, 9.0);
        let camera = recording.route.overview(viewport);
        Self {
            recording: Arc::new(recording),
            generation,
            first_ms: bounds.0,
            last_ms: bounds.1,
            playback: Playback::new(bounds),
            full,
            window: full,
            selection: None,
            selection_anchor: None,
            hover_ms: None,
            camera,
            coloring: Coloring::default(),
            preset: Some(Preset::Overview),
            viewport,
        }
    }

    pub fn preset(&self) -> Option<Preset> {
        self.preset
    }

    pub fn viewport(&self) -> Vec2 {
        self.viewport
    }

    pub fn resize_viewport(&mut self, viewport: Vec2) {
        if self.viewport != viewport {
            self.viewport = viewport;
            if let Some(preset) = self.preset {
                self.frame(preset);
            }
        }
    }

    pub fn frame(&mut self, preset: Preset) {
        let route = &self.recording.route;
        self.camera = match preset {
            Preset::Overview => route.overview(self.viewport),
            Preset::TopDown => route.top_down(self.viewport),
            Preset::From(side) => route.from_side(side, self.viewport),
        };
        self.preset = Some(preset);
    }

    pub fn move_camera(&mut self, change: CameraMove) {
        match change {
            CameraMove::Orbit { yaw, pitch } => self.camera.orbit(yaw, pitch),
            CameraMove::Pan(pixels) => self.camera.pan(pixels, self.viewport),
            CameraMove::Zoom(factor) => self.camera.zoom(factor),
        }
        self.preset = None;
    }

    pub fn flight(&self) -> &Flight {
        &self.recording.flight
    }

    pub fn cursor_ms(&self) -> i64 {
        self.playback.cursor_ms()
    }

    pub fn color(&mut self, coloring: Coloring) {
        self.coloring = coloring;
    }

    /// The chosen colours, or the usual ones while this recording cannot show them.
    pub fn coloring(&self) -> Coloring {
        match self.recording.refusal(self.coloring) {
            Some(_) => Coloring::Flown,
            None => self.coloring,
        }
    }

    /// The last sample up to a time, and where the aircraft is known to have been last.
    pub fn place_at(&self, time_ms: i64) -> Place {
        let route = &self.recording.route;
        let sample = self.flight().last_sample_at_or_before(time_ms).unwrap_or(0);
        let position = match self.flight().estimate(time_ms) {
            Estimate::Interpolated(at) => {
                route.local(DVec3::new(at.east_m, at.north_m, at.altitude_m))
            }
            _ => route.position(sample),
        };
        (sample as u32, position)
    }

    pub fn elapsed(&self, time_ms: i64) -> u64 {
        if time_ms < self.first_ms {
            0
        } else {
            self.first_ms.abs_diff(time_ms)
        }
    }

    pub fn export_range(&self) -> (i64, i64) {
        self.selection.unwrap_or_else(|| {
            self.recording
                .log()
                .bounds()
                .unwrap_or((self.first_ms, self.first_ms))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_aircraft_moves_between_samples_but_waits_at_a_gap() {
        let (threshold, control) = (GapThreshold::default(), JobControl::default());
        let sample_flight = Recording::load(Source::Sample, threshold, None, &control).unwrap();
        let mut session = Session::new(sample_flight, 1);
        let gap = session.flight().gap(0).unwrap();
        let times = session.recording.log().times()[..2].to_vec();
        let recorded = Arc::clone(&session.recording);
        let [start, end] = [0, 1].map(|sample| recorded.route.position(sample));

        session
            .playback
            .seek(times[0] + times[0].abs_diff(times[1]) as i64 / 4);
        let (sample, position) = session.place_at(session.cursor_ms());
        assert_eq!(sample, 0);
        assert!(position.distance(start.lerp(end, 0.25)) < 1e-4 * start.distance(end));
        assert!(start.distance(end) > 0.0);

        session.playback.seek(gap.left_ms + 1);
        assert_eq!(
            session.place_at(session.cursor_ms()),
            (gap.left as u32, recorded.route.position(gap.left))
        );
    }
}
