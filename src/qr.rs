// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

//! Live QR scanning from the camera analysis stream.
//!
//! Frames arrive on a camera thread; only a throttled copy is handed to a
//! worker thread so decoding never stalls the preview pipeline.  Decoded
//! corners are normalized to the analysis frame and mapped to the viewfinder
//! by the UI.

use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DECODE_INTERVAL: Duration = Duration::from_millis(180);

#[derive(Clone, Debug)]
pub struct QrDetection {
    pub text: String,
    /// Normalized corners in the analysis frame, ordered top-left, top-right,
    /// bottom-right, bottom-left.
    pub corners: [(f64, f64); 4],
}

struct Frame {
    luma: Vec<u8>,
    width: usize,
    height: usize,
}

struct Shared {
    sender: SyncSender<Frame>,
    last_submit: Option<Instant>,
}

/// Keeps the decoder thread/channel alive for the lifetime of the window.
pub struct QrScanner {
    _shared: Arc<Mutex<Shared>>,
}

/// Cloneable handle suitable for the camera-thread analysis callback.
#[derive(Clone)]
pub struct QrSubmitter {
    shared: Arc<Mutex<Shared>>,
}

impl QrScanner {
    pub fn new<F>(on_detect: F) -> (Self, QrSubmitter)
    where
        F: Fn(QrDetection) + Send + 'static,
    {
        let (sender, receiver) = mpsc::sync_channel(1);
        let shared = Arc::new(Mutex::new(Shared {
            sender,
            last_submit: None,
        }));

        std::thread::spawn(move || {
            while let Ok(frame) = receiver.recv() {
                if let Some(detection) = decode_frame(&frame) {
                    on_detect(detection);
                }
            }
        });

        (
            Self {
                _shared: Arc::clone(&shared),
            },
            QrSubmitter { shared },
        )
    }
}

impl QrSubmitter {
    /// Copy and queue a luma frame if the throttle interval has elapsed.
    pub fn submit(&self, y: &[u8], width: usize, height: usize, stride: usize) {
        if width == 0 || height == 0 || stride < width {
            return;
        }
        let needed = stride
            .saturating_mul(height.saturating_sub(1))
            .saturating_add(width);
        if y.len() < needed {
            return;
        }

        let mut shared = self
            .shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = Instant::now();
        if shared
            .last_submit
            .is_some_and(|last| now.duration_since(last) < DECODE_INTERVAL)
        {
            return;
        }
        shared.last_submit = Some(now);

        let mut luma = Vec::with_capacity(width * height);
        for row in 0..height {
            let start = row * stride;
            luma.extend_from_slice(&y[start..start + width]);
        }

        match shared.sender.try_send(Frame {
            luma,
            width,
            height,
        }) {
            Ok(()) | Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {}
        }
    }
}

fn decode_frame(frame: &Frame) -> Option<QrDetection> {
    let width = frame.width;
    let height = frame.height;
    let luma = &frame.luma;
    let mut prepared =
        rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| luma[y * width + x]);
    let grids = prepared.detect_grids();
    for grid in grids {
        let Ok((_meta, text)) = grid.decode() else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        let corners = grid.bounds.map(|point| {
            (
                (f64::from(point.x) / width as f64).clamp(0.0, 1.0),
                (f64::from(point.y) / height as f64).clamp(0.0, 1.0),
            )
        });
        return Some(QrDetection { text, corners });
    }
    None
}

