// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

use super::*;

impl CameraWindow {
    pub(crate) fn start_location(&self) {
        let imp = self.imp();
        if imp.location_stop.borrow().is_some() {
            self.update_gps_indicator();
            return;
        }

        let (sender, receiver) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        crate::location::spawn(sender, Arc::clone(&stop));
        *imp.location_rx.borrow_mut() = Some(receiver);
        *imp.location_stop.borrow_mut() = Some(stop);
        *imp.location_fix.borrow_mut() = None;
        self.start_location_poll();
        self.update_gps_indicator();
    }

    pub(super) fn start_location_poll(&self) {
        let imp = self.imp();
        if imp.location_tick.borrow().is_some() {
            return;
        }

        // Poll fixes from the portal thread on the main loop. Keeping the
        // latest fix in memory (never on disk) lets a capture use a fresh
        // position without ever reusing a stale one.
        let weak = self.downgrade();
        let id = glib::timeout_add_local(Duration::from_millis(500), move || {
            let Some(window) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let imp = window.imp();
            if let Some(rx) = imp.location_rx.borrow().as_ref() {
                let mut latest = None;
                while let Ok(fix) = rx.try_recv() {
                    latest = Some(fix);
                }
                if let Some(fix) = latest {
                    *imp.location_fix.borrow_mut() = Some(fix);
                }
            }
            window.update_gps_indicator();
            glib::ControlFlow::Continue
        });
        *imp.location_tick.borrow_mut() = Some(id);
    }

    pub(crate) fn stop_location(&self) {
        let imp = self.imp();
        if let Some(id) = imp.location_tick.borrow_mut().take() {
            id.remove();
        }
        if let Some(stop) = imp.location_stop.borrow_mut().take() {
            stop.store(true, Ordering::Relaxed);
        }
        *imp.location_rx.borrow_mut() = None;
        *imp.location_fix.borrow_mut() = None;
        self.update_gps_indicator();
    }

    pub(super) fn update_gps_indicator(&self) {
        let imp = self.imp();
        let indicator = imp.gps_indicator.get();

        if !imp.settings.geotag_photos() {
            indicator.set_visible(false);
            return;
        }

        indicator.set_visible(true);
        let fix = imp.location_fix.borrow();
        let fresh = fix
            .as_ref()
            .filter(|fix| fix.received.elapsed() <= Duration::from_secs(5));
        let usable =
            fresh.is_some_and(|fix| !imp.settings.geotag_high_accuracy() || fix.accuracy <= 10.0);

        let text = match fresh {
            Some(fix) if usable => format!("GPS: ±{:.0} m", fix.accuracy),
            Some(fix) => format!("GPS: ±{:.0} m (not used)", fix.accuracy),
            None => gettext("GPS: no fix"),
        };
        indicator.set_tooltip_text(Some(&text));
        if usable {
            indicator.remove_css_class("dim-label");
        } else {
            indicator.add_css_class("dim-label");
        }
    }

    /// Add GPS EXIF to a saved JPEG if the current fix is fresh and accurate
    /// enough. Invalid or stale positions are silently skipped so a photo is
    /// never tagged with a wrong location.
    pub(super) fn tag_photo_location(&self, path: &Path) {
        let imp = self.imp();
        let fix = if imp.settings.geotag_photos() {
            imp.location_fix.borrow().clone().filter(|fix| {
                fix.received.elapsed() <= Duration::from_secs(5)
                    && (!imp.settings.geotag_high_accuracy() || fix.accuracy <= 10.0)
            })
        } else {
            None
        };

        let Some(fix) = fix else {
            self.update_media_thumbnail(path);
            return;
        };

        let path = path.to_path_buf();
        let weak = glib::SendWeakRef::from(self.downgrade());
        std::thread::spawn(move || {
            if let Err(error) = crate::location::write_gps(&path, &fix) {
                eprintln!("GPS tag for {}: {error}", path.display());
            }
            glib::idle_add_once(move || {
                if let Some(window) = weak.upgrade() {
                    window.update_media_thumbnail(&path);
                }
            });
        });
    }

}

impl super::imp::CameraWindow {
        pub(super) fn setup_location(&self) {
            // Location updates are polled only while geotagging is enabled;
            // start_location/stop_location install and remove the timer.
            let weak = self.obj().downgrade();
            self.settings
                .gio()
                .connect_changed(Some("geotag-photos"), move |_, _| {
                    if let Some(window) = weak.upgrade() {
                        if window.imp().settings.geotag_photos() {
                            window.start_location();
                        } else {
                            window.stop_location();
                        }
                    }
                });

            if self.settings.geotag_photos() {
                self.obj().start_location();
            }
        }

}
