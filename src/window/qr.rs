// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

use super::*;
use crate::wifi::{self, WifiQr};

impl super::imp::CameraWindow {
    pub(super) fn setup_qr(&self) {
        let overlay = self.qr_overlay.get();
        let corners = Rc::clone(&self.qr_corners);
        overlay.set_draw_func(move |_, cr, width, height| {
            let Some(points) = *corners.borrow() else {
                return;
            };
            let width = width as f64;
            let height = height as f64;
            cr.move_to(points[0].0 * width, points[0].1 * height);
            for &(x, y) in &points[1..] {
                cr.line_to(x * width, y * height);
            }
            cr.close_path();
            cr.set_source_rgba(0.0, 0.55, 1.0, 0.22);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(0.2, 0.65, 1.0, 0.95);
            cr.set_line_width(3.0);
            let _ = cr.stroke();
        });

        let banner = gtk::Button::new();
        banner.add_css_class("qr-banner");
        banner.set_halign(gtk::Align::Center);
        banner.set_valign(gtk::Align::Start);
        banner.set_margin_top(16);
        banner.set_visible(false);
        banner.set_tooltip_text(Some(&gettext("Show QR code options")));

        let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let icon = gtk::Image::from_icon_name("system-search-symbolic");
        icon.set_pixel_size(18);
        let label = gtk::Label::new(None);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_max_width_chars(36);
        label.set_xalign(0.0);
        content.append(&icon);
        content.append(&label);
        banner.set_child(Some(&content));

        let weak = self.obj().downgrade();
        banner.connect_clicked(move |_| {
            if let Some(window) = weak.upgrade() {
                window.show_qr_actions();
            }
        });
        self.preview_overlay.get().add_overlay(&banner);
        *self.qr_label.borrow_mut() = Some(label);
        *self.qr_banner.borrow_mut() = Some(banner);

        let weak = glib::SendWeakRef::from(self.obj().downgrade());
        let (scanner, submitter) = crate::qr::QrScanner::new(move |detection| {
            let weak = weak.clone();
            glib::idle_add_once(move || {
                if let Some(window) = weak.upgrade() {
                    window.on_qr_detected(detection);
                }
            });
        });
        self.camera_view
            .get()
            .set_analysis_callback(move |y, width, height, stride| {
                submitter.submit(y, width, height, stride);
            });
        *self.qr_scanner.borrow_mut() = Some(scanner);
    }
}

impl CameraWindow {
    pub(super) fn on_qr_detected(&self, detection: QrDetection) {
        let corners = self
            .imp()
            .camera_view
            .get()
            .map_analysis_corners(&detection.corners);
        *self.imp().qr_corners.borrow_mut() = Some(corners);
        self.imp().qr_overlay.get().queue_draw();
        if let Some(label) = self.imp().qr_label.borrow().as_ref() {
            label.set_label(&detection.text);
        }
        if let Some(banner) = self.imp().qr_banner.borrow().as_ref() {
            banner.set_visible(true);
        }
        *self.imp().qr_detection.borrow_mut() = Some(detection);

        if let Some(id) = self.imp().qr_clear_tick.borrow_mut().take() {
            id.remove();
        }
        let weak = self.downgrade();
        let id = glib::timeout_add_local_once(Duration::from_millis(2500), move || {
            if let Some(window) = weak.upgrade() {
                window.clear_qr();
            }
        });
        *self.imp().qr_clear_tick.borrow_mut() = Some(id);
    }

    fn clear_qr(&self) {
        *self.imp().qr_detection.borrow_mut() = None;
        *self.imp().qr_corners.borrow_mut() = None;
        self.imp().qr_overlay.get().queue_draw();
        if let Some(banner) = self.imp().qr_banner.borrow().as_ref() {
            banner.set_visible(false);
        }
        self.imp().qr_clear_tick.borrow_mut().take();
    }

    fn show_qr_actions(&self) {
        let Some(detection) = self.imp().qr_detection.borrow().clone() else {
            return;
        };
        let text = detection.text.trim().to_string();
        if let Some(parsed) = wifi::parse_wifi_qr(&text) {
            match parsed {
                Ok(config) => self.show_wifi_dialog(config),
                Err(error) => self.show_wifi_error(&error, &detection.text),
            }
            return;
        }
        let url = qr_url(&text);
        let heading = if url.is_some() {
            gettext("Open Link?")
        } else {
            gettext("QR Code Detected")
        };
        let dialog = adw::AlertDialog::new(Some(&heading), Some(&text));
        if url.is_some() {
            dialog.add_response("cancel", &gettext("Cancel"));
            dialog.add_response("copy", &gettext("Copy"));
            dialog.add_response("open", &gettext("Open"));
            dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);
            dialog.set_default_response(Some("open"));
            dialog.set_close_response("cancel");
        } else {
            dialog.add_response("copy", &gettext("Copy"));
            dialog.add_response("close", &gettext("Close"));
            dialog.set_response_appearance("close", adw::ResponseAppearance::Suggested);
            dialog.set_default_response(Some("close"));
            dialog.set_close_response("close");
        }

        let weak = self.downgrade();
        let copy_text = detection.text.clone();
        dialog.connect_response(None, move |_, response| match response {
            "copy" => {
                if let Some(display) = gtk::gdk::Display::default() {
                    display.clipboard().set_text(&copy_text);
                }
                if let Some(window) = weak.upgrade() {
                    window.show_short_toast(&gettext("Copied to clipboard"));
                }
            }
            "open" => {
                let Some(window) = weak.upgrade() else {
                    return;
                };
                let Some(url) = url.as_deref() else {
                    return;
                };
                let launcher = gtk::UriLauncher::new(url);
                let weak = weak.clone();
                launcher.launch(
                    Some(&window),
                    None::<&gio::Cancellable>,
                    move |result| {
                        if let Err(error) = result {
                            if let Some(window) = weak.upgrade() {
                                window.show_toast(&format!(
                                    "{}: {error}",
                                    gettext("Could not open link")
                                ));
                            }
                        }
                    },
                );
            }
            _ => {}
        });
        dialog.present(Some(self));
    }

    fn show_wifi_dialog(&self, config: WifiQr) {
        let security = match config.security {
            wifi::WifiSecurity::Open => gettext("Open network"),
            wifi::WifiSecurity::WpaPsk => gettext("WPA/WPA2"),
            wifi::WifiSecurity::Sae => gettext("WPA3"),
        };
        let body = format!("{}\n{}", config.ssid, security);
        let dialog = adw::AlertDialog::new(Some(&gettext("Connect to Wi-Fi?")), Some(&body));
        dialog.add_response("cancel", &gettext("Cancel"));
        dialog.add_response("connect", &gettext("Connect"));
        dialog.set_response_appearance("connect", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("connect"));
        dialog.set_close_response("cancel");

        let weak = self.downgrade();
        dialog.connect_response(None, move |_, response| {
            if response != "connect" {
                return;
            }
            if let Some(window) = weak.upgrade() {
                window.connect_wifi(config.clone());
            }
        });
        dialog.present(Some(self));
    }

    fn show_wifi_error(&self, error: &str, copy_text: &str) {
        let dialog = adw::AlertDialog::new(Some(&gettext("Wi-Fi QR Code")), Some(error));
        dialog.add_response("copy", &gettext("Copy"));
        dialog.add_response("close", &gettext("Close"));
        dialog.set_response_appearance("close", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("close"));
        dialog.set_close_response("close");

        let weak = self.downgrade();
        let copy_text = copy_text.to_string();
        dialog.connect_response(None, move |_, response| {
            if response != "copy" {
                return;
            }
            if let Some(display) = gtk::gdk::Display::default() {
                display.clipboard().set_text(&copy_text);
            }
            if let Some(window) = weak.upgrade() {
                window.show_short_toast(&gettext("Copied to clipboard"));
            }
        });
        dialog.present(Some(self));
    }

    fn connect_wifi(&self, config: WifiQr) {
        let ssid = config.ssid.clone();
        self.show_progress_toast(&format!("{} {}", gettext("Connecting to"), ssid), 0);
        let weak = glib::SendWeakRef::from(self.downgrade());
        std::thread::spawn(move || {
            let result = crate::wifi::connect(&config);
            glib::idle_add_once(move || {
                if let Some(window) = weak.upgrade() {
                    match result {
                        Ok(()) => window.show_progress_toast(
                            &format!("{} {}", gettext("Connected to"), ssid),
                            3,
                        ),
                        Err(error) => window.show_progress_toast(
                            &format!("{}: {}", gettext("Could not connect"), error),
                            4,
                        ),
                    }
                }
            });
        });
    }
}

fn qr_url(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(text.to_string());
    }
    if text.contains(':') {
        return None;
    }
    let host = text.split(['/', '?', '#']).next()?;
    if host.len() < 3
        || !host.contains('.')
        || host.starts_with('.')
        || host.ends_with('.')
        || !host.chars().any(|c| c.is_ascii_alphabetic())
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
    {
        return None;
    }
    Some(format!("https://{text}"))
}
