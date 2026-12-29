// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359
//
// Camera abstraction used by the UI.  The actual capture engine is behind the
// `CameraBackend` trait so a future V4L2/libcamera backend can be added without
// touching the window or preview widget.

#[cfg(feature = "camera2")]
mod camera2;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Facing {
    Front,
    #[default]
    Back,
}

/// Manual-control limits advertised by the open camera.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ManualControls {
    pub supported: bool,
    pub iso_min: i32,
    pub iso_max: i32,
    pub exposure_min_ns: i64,
    pub exposure_max_ns: i64,
    pub ev_min: i32,
    pub ev_max: i32,
    pub ev_step: f32,
    pub min_focus_distance: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraInfo {
    pub id: String,
    pub facing: Facing,
    pub sensor_orientation: i32,
    /// Human-readable label assigned by `CameraSession` ("Back Camera 2", …).
    pub label: String,
}

/// Called after a still has been written (or failed to write).  The callback
/// runs on the camera/writer thread, so the UI layer must marshal it to the
/// main context before touching widgets.
pub type PhotoCallback = Box<dyn Fn(&str, bool) + Send + Sync + 'static>;

/// Called on a camera thread when a single still capture's sensor exposure
/// starts.
pub type ShutterCallback = Box<dyn Fn(i64) + Send + Sync + 'static>;

/// Called on a camera thread with the luma plane of the preview analysis
/// stream (used for live QR scanning).  The slice is only valid during the
/// call; copy anything that must outlive it.
pub type AnalysisCallback =
    Box<dyn Fn(&[u8], usize, usize, usize) + Send + Sync + 'static>;

/// Shared slot between `CameraSession` and the C trampoline.  It is kept
/// separate from the backend so changing the callback never requires reopening
/// the camera.
pub(crate) type PhotoSink = Arc<Mutex<Option<PhotoCallback>>>;
pub(crate) type ShutterSink = Arc<Mutex<Option<ShutterCallback>>>;
pub(crate) type AnalysisSink = Arc<Mutex<Option<AnalysisCallback>>>;

#[derive(Debug)]
pub enum CameraError {
    Unavailable,
    NotOpen,
    OpenFailed,
    PreviewFailed,
    CaptureFailed,
    VideoModeFailed,
    RecordingFailed,
    Busy,
    InvalidPath,
    Gl(String),
}

impl fmt::Display for CameraError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str("no camera backend is available"),
            Self::NotOpen => f.write_str("the camera is not open"),
            Self::OpenFailed => f.write_str("the camera could not be opened"),
            Self::PreviewFailed => f.write_str("the preview could not be started"),
            Self::CaptureFailed => f.write_str("the photo could not be captured"),
            Self::VideoModeFailed => f.write_str("video mode could not be started"),
            Self::RecordingFailed => f.write_str("the video could not be recorded"),
            Self::Busy => f.write_str("stop recording or leave video mode first"),
            Self::InvalidPath => f.write_str("the destination path is not valid"),
            Self::Gl(message) => write!(f, "OpenGL error: {message}"),
        }
    }
}

impl std::error::Error for CameraError {}

pub trait CameraBackend {
    fn open_first(&mut self) -> Result<Vec<CameraInfo>, CameraError>;
    fn open(&mut self, id: &str) -> Result<(), CameraError>;
    fn close(&mut self);
    fn sensor_orientation(&self) -> i32;
    fn start_preview(
        &mut self,
        width: i32,
        height: i32,
        with_still: bool,
    ) -> Result<(), CameraError>;
    fn stop_preview(&mut self);
    fn jpeg_sizes(&self) -> Vec<(i32, i32)>;
    fn set_jpeg_size(&mut self, width: i32, height: i32);
    fn set_jpeg_quality(&mut self, quality: i32);
    fn render_preview(
        &mut self,
        width: i32,
        height: i32,
        rotation: i32,
        crop_x: f32,
        crop_y: f32,
    ) -> bool;
    fn capture_photo(&mut self, path: &Path) -> Result<(), CameraError>;
    fn capture_burst(&mut self, paths: &[PathBuf], ev_brackets: &[i32]) -> Result<(), CameraError>;
    fn enter_video_mode(
        &mut self,
        width: i32,
        height: i32,
        fps: i32,
        bitrate: i32,
    ) -> Result<(), CameraError>;
    fn exit_video_mode(&mut self);
    fn prepare_recording(&mut self) -> bool;
    fn release_recording(&mut self);
    fn start_recording(
        &mut self,
        path: &Path,
        width: i32,
        height: i32,
        fps: i32,
        bitrate: i32,
    ) -> Result<(), CameraError>;
    fn stop_recording(&mut self);
    fn is_recording(&self) -> bool;
    fn recording_write_failed(&self) -> bool;
    fn set_video_stabilization(&mut self, on: bool);
    fn set_device_rotation(&mut self, degrees: i32);
    fn set_preview_mirror(&mut self, mirror: bool);
    fn max_zoom(&self) -> f32;
    fn set_zoom(&mut self, ratio: f32);
    fn set_focus_point(&mut self, x: f32, y: f32);
    fn focus_assist_lit(&self) -> bool;
    fn af_state(&self) -> i32;
    fn clear_focus_assist(&mut self);
    fn set_torch(&mut self, on: bool);
    fn set_flash_mode(&mut self, mode: i32);
    fn set_auto_exposure(&mut self);
    fn set_manual_exposure(&mut self, iso: i32, exposure_ns: i64);
    fn set_exposure_compensation(&mut self, steps: i32);
    fn set_ae_lock(&mut self, lock: bool);
    fn set_awb_lock(&mut self, lock: bool);
    fn set_focus_distance(&mut self, diopters: f32);
    fn manual_controls(&self) -> ManualControls;
}

fn create_backend(
    photo_sink: PhotoSink,
    shutter_sink: ShutterSink,
    analysis_sink: AnalysisSink,
) -> Result<Box<dyn CameraBackend>, CameraError> {
    #[cfg(feature = "camera2")]
    {
        Ok(Box::new(camera2::Camera2Backend::new(
            photo_sink,
            shutter_sink,
            analysis_sink,
        )?))
    }

    #[cfg(not(feature = "camera2"))]
    {
        let _ = (photo_sink, shutter_sink, analysis_sink);
        Err(CameraError::Unavailable)
    }
}

fn label_cameras(cameras: &mut [CameraInfo]) {
    let mut back = 0;
    let mut front = 0;

    for camera in cameras {
        match camera.facing {
            Facing::Back => {
                back += 1;
                camera.label = if back == 1 {
                    "Back Camera".to_string()
                } else {
                    format!("Back Camera {back}")
                };
            }
            Facing::Front => {
                front += 1;
                camera.label = if front == 1 {
                    "Front Camera".to_string()
                } else {
                    format!("Front Camera {front}")
                };
            }
        }
    }
}

/// Owns the active backend and exposes the small surface the UI needs.
#[derive(Default)]
pub struct CameraSession {
    backend: Option<Box<dyn CameraBackend>>,
    cameras: Vec<CameraInfo>,
    current: usize,
    device_rotation: i32,
    photo_sink: PhotoSink,
    shutter_sink: ShutterSink,
    analysis_sink: AnalysisSink,
}

impl CameraSession {
    pub fn current(&self) -> Option<&CameraInfo> {
        self.cameras.get(self.current)
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current().map(|_| self.current)
    }

    pub fn cameras(&self) -> &[CameraInfo] {
        &self.cameras
    }

    pub fn is_open(&self) -> bool {
        self.backend.is_some()
    }

    pub fn set_device_rotation(&mut self, degrees: i32) {
        self.device_rotation = degrees;
        if let Some(backend) = self.backend.as_mut() {
            backend.set_device_rotation(degrees);
        }
    }

    /// Install (or clear) the still-capture result callback.  Safe to call
    /// before or after opening; the sink is shared with any backend created
    /// later.
    pub fn set_photo_callback(&self, callback: Option<PhotoCallback>) {
        *self
            .photo_sink
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = callback;
    }

    /// Install (or clear) the shutter-start callback for single stills.
    pub fn set_shutter_callback(&self, callback: Option<ShutterCallback>) {
        *self
            .shutter_sink
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = callback;
    }

    /// Install (or clear) the analysis-stream callback.  The callback receives
    /// luma frames on a camera thread while the photo preview is active.
    pub fn set_analysis_callback(&self, callback: Option<AnalysisCallback>) {
        *self
            .analysis_sink
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = callback;
    }

    /// Open the first back camera (or the first camera if there is no back one).
    pub fn open_first(&mut self) -> Result<(), CameraError> {
        self.close();

        let mut backend = create_backend(
            Arc::clone(&self.photo_sink),
            Arc::clone(&self.shutter_sink),
            Arc::clone(&self.analysis_sink),
        )?;
        let mut cameras = backend.open_first()?;
        label_cameras(&mut cameras);

        let index = cameras
            .iter()
            .position(|camera| camera.facing == Facing::Back)
            .unwrap_or(0);

        self.cameras = cameras;
        self.current = index;
        self.backend = Some(backend);
        self.apply_controls();
        Ok(())
    }

    /// Flip between the main back and front cameras.  The secondary back
    /// camera is intentionally skipped; use `select` for that.
    pub fn flip(&mut self) -> Result<CameraInfo, CameraError> {
        let facing = self
            .current()
            .map(|camera| camera.facing)
            .ok_or(CameraError::NotOpen)?;
        let target = self
            .cameras
            .iter()
            .position(|camera| camera.facing != facing)
            .ok_or(CameraError::NotOpen)?;
        self.select(target)
    }

    /// Open a camera by its index in `cameras()`.
    pub fn select(&mut self, index: usize) -> Result<CameraInfo, CameraError> {
        let info = self
            .cameras
            .get(index)
            .cloned()
            .ok_or(CameraError::NotOpen)?;
        {
            let backend = self.backend.as_mut().ok_or(CameraError::NotOpen)?;
            backend.open(&info.id)?;
        }

        self.current = index;
        self.apply_controls();
        Ok(info)
    }

    fn apply_controls(&mut self) {
        let degrees = self.device_rotation;
        let mirror = self
            .current()
            .map(|camera| camera.facing == Facing::Front)
            .unwrap_or(false);

        if let Some(backend) = self.backend.as_mut() {
            backend.set_device_rotation(degrees);
            backend.set_preview_mirror(mirror);
        }
    }

    pub fn start_preview(
        &mut self,
        width: i32,
        height: i32,
        with_still: bool,
    ) -> Result<(), CameraError> {
        self.backend
            .as_mut()
            .ok_or(CameraError::NotOpen)?
            .start_preview(width, height, with_still)
    }

    pub fn render_preview(
        &mut self,
        width: i32,
        height: i32,
        rotation: i32,
        crop_x: f32,
        crop_y: f32,
    ) -> bool {
        self.backend
            .as_mut()
            .map(|backend| backend.render_preview(width, height, rotation, crop_x, crop_y))
            .unwrap_or(false)
    }

    pub fn stop_preview(&mut self) {
        if let Some(backend) = self.backend.as_mut() {
            backend.stop_preview();
        }
    }

    pub fn jpeg_sizes(&self) -> Vec<(i32, i32)> {
        self.backend
            .as_ref()
            .map(|backend| backend.jpeg_sizes())
            .unwrap_or_default()
    }

    pub fn set_jpeg_size(&mut self, width: i32, height: i32) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_jpeg_size(width, height);
        }
    }

    pub fn set_jpeg_quality(&mut self, quality: i32) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_jpeg_quality(quality);
        }
    }

    pub fn sensor_orientation(&self) -> i32 {
        self.backend
            .as_ref()
            .map(|backend| backend.sensor_orientation())
            .unwrap_or(0)
    }

    pub fn capture_photo(&mut self, path: &Path) -> Result<(), CameraError> {
        self.backend
            .as_mut()
            .ok_or(CameraError::NotOpen)?
            .capture_photo(path)
    }

    pub fn capture_burst(
        &mut self,
        paths: &[PathBuf],
        ev_brackets: &[i32],
    ) -> Result<(), CameraError> {
        self.backend
            .as_mut()
            .ok_or(CameraError::NotOpen)?
            .capture_burst(paths, ev_brackets)
    }

    pub fn enter_video_mode(
        &mut self,
        width: i32,
        height: i32,
        fps: i32,
        bitrate: i32,
    ) -> Result<(), CameraError> {
        self.backend
            .as_mut()
            .ok_or(CameraError::NotOpen)?
            .enter_video_mode(width, height, fps, bitrate)
    }

    pub fn exit_video_mode(&mut self) {
        if let Some(backend) = self.backend.as_mut() {
            backend.exit_video_mode();
        }
    }

    pub fn prepare_recording(&mut self) -> bool {
        self.backend
            .as_mut()
            .map(|backend| backend.prepare_recording())
            .unwrap_or(false)
    }

    pub fn release_recording(&mut self) {
        if let Some(backend) = self.backend.as_mut() {
            backend.release_recording();
        }
    }

    pub fn start_recording(
        &mut self,
        path: &Path,
        width: i32,
        height: i32,
        fps: i32,
        bitrate: i32,
    ) -> Result<(), CameraError> {
        self.backend
            .as_mut()
            .ok_or(CameraError::NotOpen)?
            .start_recording(path, width, height, fps, bitrate)
    }

    pub fn stop_recording(&mut self) {
        if let Some(backend) = self.backend.as_mut() {
            backend.stop_recording();
        }
    }

    pub fn is_recording(&self) -> bool {
        self.backend
            .as_ref()
            .map(|backend| backend.is_recording())
            .unwrap_or(false)
    }

    pub fn recording_write_failed(&self) -> bool {
        self.backend
            .as_ref()
            .map(|backend| backend.recording_write_failed())
            .unwrap_or(false)
    }

    pub fn set_video_stabilization(&mut self, on: bool) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_video_stabilization(on);
        }
    }

    pub fn max_zoom(&self) -> f32 {
        self.backend
            .as_ref()
            .map(|backend| backend.max_zoom())
            .unwrap_or(1.0)
    }

    pub fn set_zoom(&mut self, ratio: f32) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_zoom(ratio);
        }
    }

    pub fn set_focus_point(&mut self, x: f32, y: f32) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_focus_point(x, y);
        }
    }

    pub fn focus_assist_lit(&self) -> bool {
        self.backend
            .as_ref()
            .map(|backend| backend.focus_assist_lit())
            .unwrap_or(false)
    }

    pub fn af_state(&self) -> i32 {
        self.backend
            .as_ref()
            .map(|backend| backend.af_state())
            .unwrap_or(0)
    }

    pub fn clear_focus_assist(&mut self) {
        if let Some(backend) = self.backend.as_mut() {
            backend.clear_focus_assist();
        }
    }

    pub fn set_torch(&mut self, on: bool) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_torch(on);
        }
    }

    pub fn set_flash_mode(&mut self, mode: i32) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_flash_mode(mode);
        }
    }

    pub fn set_auto_exposure(&mut self) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_auto_exposure();
        }
    }

    pub fn set_manual_exposure(&mut self, iso: i32, exposure_ns: i64) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_manual_exposure(iso, exposure_ns);
        }
    }

    pub fn set_exposure_compensation(&mut self, steps: i32) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_exposure_compensation(steps);
        }
    }

    pub fn set_ae_lock(&mut self, lock: bool) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_ae_lock(lock);
        }
    }

    pub fn set_awb_lock(&mut self, lock: bool) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_awb_lock(lock);
        }
    }

    pub fn set_focus_distance(&mut self, diopters: f32) {
        if let Some(backend) = self.backend.as_mut() {
            backend.set_focus_distance(diopters);
        }
    }

    pub fn manual_controls(&self) -> ManualControls {
        self.backend
            .as_ref()
            .map(|backend| backend.manual_controls())
            .unwrap_or_default()
    }

    pub fn close(&mut self) {
        if let Some(mut backend) = self.backend.take() {
            backend.stop_preview();
            backend.close();
        }
    }
}

impl Drop for CameraSession {
    fn drop(&mut self) {
        self.close();
    }
}
