// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

use super::*;

fn iso_bounds(limits: crate::camera::ManualControls) -> (f64, f64) {
    let min = limits.iso_min.max(1) as f64;
    let max = limits.iso_max.max(limits.iso_min + 1) as f64;
    (min, max)
}

fn iso_from_slider(limits: crate::camera::ManualControls, t: f64) -> i32 {
    let (min, max) = iso_bounds(limits);
    if max <= min {
        return min as i32;
    }
    (min * (max / min).powf(t.clamp(0.0, 1.0))).round() as i32
}

fn slider_from_iso(limits: crate::camera::ManualControls, iso: i32) -> f64 {
    let (min, max) = iso_bounds(limits);
    if max <= min {
        return 0.5;
    }
    ((iso.max(min as i32) as f64 / min).ln() / (max / min).ln()).clamp(0.0, 1.0)
}

fn ns_bounds(limits: crate::camera::ManualControls) -> (f64, f64) {
    let min = limits.exposure_min_ns.max(1) as f64;
    let max = limits.exposure_max_ns.max(limits.exposure_min_ns + 1) as f64;
    (min, max)
}

fn ns_from_slider(limits: crate::camera::ManualControls, t: f64) -> i64 {
    let (min, max) = ns_bounds(limits);
    if max <= min {
        return min as i64;
    }
    (min * (max / min).powf(t.clamp(0.0, 1.0))).round() as i64
}

fn slider_from_ns(limits: crate::camera::ManualControls, ns: i64) -> f64 {
    let (min, max) = ns_bounds(limits);
    if max <= min {
        return 0.5;
    }
    ((ns.max(min as i64) as f64 / min).ln() / (max / min).ln()).clamp(0.0, 1.0)
}

fn format_shutter(ns: i64) -> String {
    let ns = ns.max(1);
    if ns >= 500_000_000 {
        format!("{:.1} s", ns as f64 / 1_000_000_000.0)
    } else {
        format!("1/{:.0} s", 1_000_000_000.0 / ns as f64)
    }
}

impl CameraWindow {
    /// Reserve space below the preview for the Pro panel only when the current
    /// preview aspect leaves vertical slack (e.g. 4:3). 16:9 is height-limited,
    /// so the panel overlays it instead of shrinking the image.
    fn update_preview_panel_margin(&self, open: bool) {
        let imp = self.imp();
        let spacer = imp.preview_panel_spacer.get();
        if !open {
            spacer.set_size_request(-1, 0);
            return;
        }

        // Portrait 4:3, 5:4, 1:1 and similar leave vertical slack, so reserve
        // the panel's height and move the preview up. 16:9 is height-limited,
        // so the panel overlays it instead of shrinking the image.
        let aspect = imp.camera_view.get().preview_aspect();
        let reserve = if aspect > 0.65 { 220 } else { 0 };
        spacer.set_size_request(-1, reserve);
    }

    pub(super) fn update_manual_controls(&self) {
        let imp = self.imp();
        let view = imp.camera_view.get();
        let limits = if view.ready() {
            view.manual_controls()
        } else {
            crate::camera::ManualControls::default()
        };
        *imp.manual_limits.borrow_mut() = limits;

        if !view.ready() {
            imp.iso_scale.set_sensitive(false);
            imp.shutter_scale.set_sensitive(false);
            imp.exposure_auto_button.set_sensitive(false);
            return;
        }

        // A camera or mode change invalidates the old exposure values.
        imp.manual_syncing.set(true);
        imp.exposure_auto_button.set_active(true);
        imp.manual_active.set(false);
        imp.iso_scale.set_value(slider_from_iso(limits, 400));
        imp.shutter_scale
            .set_value(slider_from_ns(limits, 16_666_667));
        imp.ae_lock_button.set_active(false);
        imp.awb_lock_button.set_active(false);
        view.set_auto_exposure();
        view.set_ae_lock(false);
        view.set_awb_lock(false);

        let ev = imp.ev_touch_scale.adjustment();
        ev.set_lower(limits.ev_min as f64);
        ev.set_upper(limits.ev_max as f64);
        ev.set_value(0.0);
        imp.ev_control.set_visible(false);
        imp.manual_syncing.set(false);

        self.update_manual_labels();
        self.update_manual_sensitivity();
        self.update_preview_panel_margin(imp.manual_revealer.reveals_child());
    }

    pub(super) fn update_manual_sensitivity(&self) {
        let imp = self.imp();
        let limits = *imp.manual_limits.borrow();
        imp.iso_scale.set_sensitive(limits.supported);
        imp.shutter_scale.set_sensitive(limits.supported);
        imp.exposure_auto_button.set_sensitive(limits.supported);
    }

    fn update_manual_labels(&self) {
        let imp = self.imp();
        let limits = *imp.manual_limits.borrow();

        let iso = iso_from_slider(limits, imp.iso_scale.value());
        imp.iso_value.set_label(&format!("ISO {iso}"));

        let ns = ns_from_slider(limits, imp.shutter_scale.value());
        imp.shutter_value.set_label(&format_shutter(ns));
    }

    fn apply_manual_exposure(&self) {
        let imp = self.imp();
        let limits = *imp.manual_limits.borrow();
        let view = imp.camera_view.get();
        if !view.ready() || !limits.supported {
            return;
        }

        let iso = iso_from_slider(limits, imp.iso_scale.value());
        let ns = ns_from_slider(limits, imp.shutter_scale.value());
        view.set_manual_exposure(iso, ns);
        imp.manual_active.set(true);
        imp.exposure_auto_button.set_active(false);
        imp.ev_control.set_visible(false);
        self.update_manual_labels();
        self.update_manual_sensitivity();
    }

    fn apply_ev_touch(&self) {
        let imp = self.imp();
        let limits = *imp.manual_limits.borrow();
        if limits.ev_max <= limits.ev_min || imp.manual_active.get() {
            return;
        }

        // The HAL's EV index runs opposite to the slider: dragging up should
        // brighten, so negate the index while keeping the slider's direction.
        let steps =
            (-(imp.ev_touch_scale.value().round() as i32)).clamp(limits.ev_min, limits.ev_max);
        imp.camera_view.get().set_exposure_compensation(steps);
        self.restart_focus_timeout();
    }

}

impl super::imp::CameraWindow {
        pub(super) fn setup_manual(&self) {
            let weak = self.obj().downgrade();
            self.manual_controls_button.connect_toggled(move |button| {
                if let Some(window) = weak.upgrade() {
                    button.remove_css_class("pro-on");
                    if button.is_active() {
                        button.add_css_class("pro-on");
                    }
                    if button.is_active() && window.imp().hdr_enabled.get() {
                        window.imp().hdr_button.set_active(false);
                    }
                    window
                        .imp()
                        .manual_revealer
                        .set_reveal_child(button.is_active());
                    window.update_preview_panel_margin(button.is_active());
                }
            });

            for scale in [&self.iso_scale, &self.shutter_scale] {
                let weak = self.obj().downgrade();
                scale.connect_value_changed(move |_| {
                    if let Some(window) = weak.upgrade() {
                        if !window.imp().manual_syncing.get() {
                            window.apply_manual_exposure();
                        }
                    }
                });
            }

            let weak = self.obj().downgrade();
            self.exposure_auto_button.connect_clicked(move |button| {
                if let Some(window) = weak.upgrade() {
                    if button.is_active() {
                        window.imp().camera_view.get().set_auto_exposure();
                        window.imp().manual_active.set(false);
                        window.update_manual_sensitivity();
                    } else {
                        window.apply_manual_exposure();
                    }
                }
            });

            let weak = self.obj().downgrade();
            self.ev_touch_scale.connect_value_changed(move |_| {
                if let Some(window) = weak.upgrade() {
                    if !window.imp().manual_syncing.get() {
                        window.apply_ev_touch();
                    }
                }
            });

            let weak = self.obj().downgrade();
            self.ae_lock_button.connect_toggled(move |button| {
                if let Some(window) = weak.upgrade() {
                    window
                        .imp()
                        .camera_view
                        .get()
                        .set_ae_lock(button.is_active());
                }
            });

            let weak = self.obj().downgrade();
            self.awb_lock_button.connect_toggled(move |button| {
                if let Some(window) = weak.upgrade() {
                    window
                        .imp()
                        .camera_view
                        .get()
                        .set_awb_lock(button.is_active());
                }
            });
        }

}
