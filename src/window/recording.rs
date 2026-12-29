// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

use super::*;

impl CameraWindow {
    pub(super) fn start_recording(&self) {
        self.clear_focus_assist();
        let path = match crate::media::next_video_path() {
            Ok(path) => path,
            Err(error) => {
                self.show_toast(&format!("{}: {error}", gettext("Could not prepare video")));
                return;
            }
        };

        match self.imp().camera_view.start_recording(&path) {
            Ok(()) => {
                *self.imp().recording_path.borrow_mut() = Some(path);
                self.imp().recording_started.set(Some(Instant::now()));
                self.imp().recording_label.set_label("● 00:00");
                self.imp().recording_label.set_visible(true);
                self.start_recording_tick();
                self.update_mode_ui();
            }
            Err(error) => {
                self.show_toast(&format!(
                    "{}: {error}",
                    gettext("Could not start recording")
                ));
            }
        }
    }

    pub(super) fn stop_recording(&self) {
        let path = self.imp().recording_path.borrow_mut().take();
        let result = self.imp().camera_view.stop_recording();

        self.stop_recording_tick();
        self.imp().recording_started.set(None);
        self.imp().recording_label.set_visible(false);
        self.update_mode_ui();

        match result {
            Ok(false) => {
                if let Some(path) = path {
                    self.update_media_thumbnail(&path);
                }
                self.show_short_toast(&gettext("Video saved"));
            }
            Ok(true) => self.show_toast(&gettext("Video may be incomplete")),
            Err(error) => {
                self.show_toast(&format!("{}: {error}", gettext("Recording failed")));
            }
        }
    }

    fn start_recording_tick(&self) {
        if self.imp().recording_tick.borrow().is_some() {
            return;
        }

        let weak = self.downgrade();
        let id = glib::timeout_add_local(Duration::from_secs(1), move || match weak.upgrade() {
            Some(window) => {
                let Some(started) = window.imp().recording_started.get() else {
                    return glib::ControlFlow::Break;
                };
                let seconds = started.elapsed().as_secs();
                window.imp().recording_label.set_label(&format!(
                    "● {:02}:{:02}",
                    seconds / 60,
                    seconds % 60
                ));
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });

        *self.imp().recording_tick.borrow_mut() = Some(id);
    }

    pub(super) fn stop_recording_tick(&self) {
        if let Some(id) = self.imp().recording_tick.borrow_mut().take() {
            id.remove();
        }
    }

}
