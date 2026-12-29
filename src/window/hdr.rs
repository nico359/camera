// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

use super::*;

/// In-flight HDR burst state, collected from the still-capture callbacks.
pub(super) struct HdrBurst {
    temp_paths: Vec<PathBuf>,
    output_path: PathBuf,
    ev0_path: Option<PathBuf>,
    callbacks: u8,
    failed: bool,
}

/// Name the fused HDR result next to the normal photo path, marking it _HDR.
fn next_hdr_path() -> Result<PathBuf, String> {
    let path = crate::media::next_photo_path()?;
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| "invalid photo path".to_string())?;
    Ok(path.with_file_name(format!("{stem}_HDR.jpg")))
}


impl CameraWindow {
    /// Feed one still-capture callback into the active HDR burst. Returns true
    /// when this callback belongs to an HDR capture.
    pub(super) fn handle_hdr_photo_result(&self, ok: bool) -> bool {
        let mut finished = None;
        let active_burst = {
            let mut slot = self.imp().hdr_burst.borrow_mut();
            if let Some(burst) = slot.as_mut() {
                burst.callbacks = burst.callbacks.saturating_add(1);
                if !ok {
                    burst.failed = true;
                }
                if burst.callbacks >= crate::hdr::HDR_FRAMES as u8 {
                    finished = slot.take();
                }
                true
            } else {
                false
            }
        };

        if let Some(burst) = finished {
            if burst.failed {
                self.finish_hdr_failure(burst);
            } else {
                self.start_hdr_processing(burst);
            }
        }
        active_burst
    }
}
impl CameraWindow {
    pub(super) fn capture_hdr(&self) {
        let imp = self.imp();
        let output_path = match next_hdr_path() {
            Ok(path) => path,
            Err(error) => {
                self.show_toast(&format!("{}: {error}", gettext("Could not prepare photo")));
                return;
            }
        };

        let stem = output_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("hdr");
        let brackets = crate::hdr::ev_brackets(imp.settings.hdr_bracket_ev());
        let temp_dir = std::env::temp_dir();
        let temp_paths: Vec<PathBuf> = (0..brackets.len())
            .map(|index| temp_dir.join(format!("camera_hdr_{stem}_{index}.jpg")))
            .collect();

        let timeout_output = output_path.clone();
        let ev0_path = if imp.settings.hdr_save_ev0() {
            Some(output_path.with_file_name(format!("{stem}_EV0.jpg")))
        } else {
            None
        };
        *imp.hdr_burst.borrow_mut() = Some(HdrBurst {
            temp_paths: temp_paths.clone(),
            output_path,
            ev0_path,
            callbacks: 0,
            failed: false,
        });
        imp.hdr_busy.set(true);
        self.update_mode_ui();
        self.show_progress_toast(&gettext("Hold still…"), 1);

        // The HAL normally reports all three stills, but a stuck burst must
        // not leave the shutter disabled forever.
        let weak = self.downgrade();
        glib::timeout_add_local_once(Duration::from_secs(5), move || {
            if let Some(window) = weak.upgrade() {
                let burst = {
                    let mut slot = window.imp().hdr_burst.borrow_mut();
                    if slot
                        .as_ref()
                        .is_some_and(|burst| burst.output_path == timeout_output)
                    {
                        slot.take()
                    } else {
                        None
                    }
                };
                if let Some(burst) = burst {
                    window.finish_hdr_failure(burst);
                }
            }
        });

        if let Err(error) = imp
            .camera_view
            .get()
            .capture_burst(&temp_paths, &brackets)
        {
            *imp.hdr_burst.borrow_mut() = None;
            imp.hdr_busy.set(false);
            for path in &temp_paths {
                let _ = std::fs::remove_file(path);
            }
            self.update_mode_ui();
            self.show_toast(&format!(
                "{}: {error}",
                gettext("Could not start HDR capture")
            ));
        }
    }

    pub(super) fn start_hdr_processing(&self, burst: HdrBurst) {
        self.show_progress_toast(&gettext("Processing HDR…"), 0);
        let temp_paths = burst.temp_paths;
        let output_path = burst.output_path;
        let ev0_path = burst.ev0_path;
        let weak = glib::SendWeakRef::from(self.downgrade());
        std::thread::spawn(move || {
            let ev0_saved = ev0_path
                .as_ref()
                .is_some_and(|path| std::fs::copy(&temp_paths[1], path).is_ok());
            let result = crate::hdr::process_brackets(&temp_paths, &output_path);
            if std::env::var_os("CAMERA_KEEP_HDR_TEMPS").is_none() {
                for path in &temp_paths {
                    let _ = std::fs::remove_file(path);
                }
            }
            glib::idle_add_once(move || {
                if let Some(window) = weak.upgrade() {
                    window.imp().hdr_busy.set(false);
                    window.update_mode_ui();
                    match result {
                        Ok(()) => {
                            if ev0_saved {
                                if let Some(ev0_path) = &ev0_path {
                                    window.tag_photo_location(ev0_path);
                                }
                            }
                            window.tag_photo_location(&output_path);
                            window.show_progress_toast(&gettext("HDR photo saved"), 2);
                        }
                        Err(error) => {
                            let _ = std::fs::remove_file(&output_path);
                            window.show_progress_toast(
                                &format!("{}: {error}", gettext("HDR processing failed")),
                                4,
                            );
                        }
                    }
                }
            });
        });
    }

    pub(super) fn finish_hdr_failure(&self, burst: HdrBurst) {
        for path in &burst.temp_paths {
            let _ = std::fs::remove_file(path);
        }
        self.imp().hdr_busy.set(false);
        self.update_mode_ui();
        self.show_progress_toast(&gettext("HDR capture failed"), 3);
    }

}
