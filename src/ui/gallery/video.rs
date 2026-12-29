// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gdk;

use super::cache::{self, poster_cache_path, store_video_poster};
use super::POSTER_MAX;

/// One video page. The media stream is created only while the page is the
/// current one, so swiping never has several decoders running at once. A
/// poster frame is captured from the first rendered frame and reused.
pub(super) struct VideoPage {
    pub(super) root: gtk::Overlay,
    picture: gtk::Picture,
    button: gtk::Button,
    controls: gtk::Box,
    control_button: gtk::Button,
    seek: gtk::Scale,
    time_label: gtk::Label,
    spinner: gtk::Spinner,
    path: PathBuf,
    media: RefCell<Option<gtk::MediaFile>>,
    pub(super) poster: RefCell<Option<gdk::Texture>>,
    realized: Cell<bool>,
    showing_stream: Cell<bool>,
    scrubbing: Cell<bool>,
    updating: Cell<bool>,
    tick: RefCell<Option<gtk::glib::SourceId>>,
}


impl VideoPage {
    pub(super) fn new(path: &Path, info: Rc<dyn Fn()>) -> Rc<Self> {
        let root = gtk::Overlay::new();
        root.add_css_class("gallery-page");
        root.set_hexpand(true);
        root.set_vexpand(true);

        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_can_shrink(true);
        picture.set_hexpand(true);
        picture.set_vexpand(true);
        picture.add_css_class("gallery-video");
        root.set_child(Some(&picture));

        let drag = gtk::GestureDrag::new();
        let info_cb = info.clone();
        drag.connect_drag_end(move |_, dx, dy| {
            if dy <= -80.0 && dy.abs() > dx.abs() * 1.4 {
                info_cb();
            }
        });
        picture.add_controller(drag);

        let spinner = gtk::Spinner::new();
        spinner.set_halign(gtk::Align::Center);
        spinner.set_valign(gtk::Align::Center);
        spinner.set_size_request(48, 48);
        spinner.set_visible(false);
        root.add_overlay(&spinner);

        let button = gtk::Button::from_icon_name("media-playback-start-symbolic");
        button.add_css_class("circular");
        button.add_css_class("osd");
        button.add_css_class("gallery-play");
        button.set_halign(gtk::Align::Center);
        button.set_valign(gtk::Align::Center);
        button.set_size_request(72, 72);
        button.set_visible(false);
        root.add_overlay(&button);

        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        controls.add_css_class("gallery-controls");
        controls.set_halign(gtk::Align::Fill);
        controls.set_valign(gtk::Align::End);
        controls.set_margin_start(12);
        controls.set_margin_end(12);
        controls.set_margin_bottom(12);
        controls.set_visible(false);

        let control_button = gtk::Button::from_icon_name("media-playback-start-symbolic");
        control_button.add_css_class("flat");
        control_button.add_css_class("circular");
        control_button.set_tooltip_text(Some(&gettext("Play")));
        control_button.set_valign(gtk::Align::Center);
        control_button.set_size_request(40, 40);

        let seek = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 1.0);
        seek.set_draw_value(false);
        seek.set_hexpand(true);
        seek.set_valign(gtk::Align::Center);
        seek.set_round_digits(0);
        seek.set_sensitive(false);
        seek.add_css_class("gallery-seek");

        let time_label = gtk::Label::new(Some("0:00 / 0:00"));
        time_label.add_css_class("caption");
        time_label.add_css_class("numeric");
        time_label.set_xalign(1.0);
        time_label.set_width_chars(11);
        time_label.set_valign(gtk::Align::Center);

        controls.append(&control_button);
        controls.append(&seek);
        controls.append(&time_label);
        root.add_overlay(&controls);

        let poster = cache::poster_cache_get(path).or_else(|| {
            let cache_path = poster_cache_path(path)?;
            gdk::Texture::from_filename(&cache_path).ok()
        });
        if let Some(poster) = &poster {
            picture.set_paintable(Some(poster));
        }

        let page = Rc::new(Self {
            root,
            picture,
            button,
            controls,
            control_button,
            seek,
            time_label,
            spinner,
            path: path.to_path_buf(),
            media: RefCell::new(None),
            poster: RefCell::new(poster),
            realized: Cell::new(false),
            showing_stream: Cell::new(false),
            scrubbing: Cell::new(false),
            updating: Cell::new(false),
            tick: RefCell::new(None),
        });

        let weak = Rc::downgrade(&page);
        page.button.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.toggle();
            }
        });

        let weak = Rc::downgrade(&page);
        page.control_button.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.toggle();
            }
        });

        let weak = Rc::downgrade(&page);
        page.seek.connect_value_changed(move |scale| {
            let Some(page) = weak.upgrade() else {
                return;
            };
            if page.updating.get() || page.scrubbing.get() {
                return;
            }
            page.seek_to(scale.value());
        });

        let drag = gtk::GestureDrag::new();
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&page);
        drag.connect_drag_begin(move |_, _, _| {
            if let Some(page) = weak.upgrade() {
                page.scrubbing.set(true);
            }
        });
        let weak = Rc::downgrade(&page);
        drag.connect_drag_end(move |_, _, _| {
            if let Some(page) = weak.upgrade() {
                page.scrubbing.set(false);
                page.seek_to(page.seek.value());
            }
        });
        page.seek.add_controller(drag);

        // A GtkMediaFile only produces video frames once it is realized with
        // the widget's GdkSurface; GtkVideo does this internally, a plain
        // GtkPicture does not.
        let weak = Rc::downgrade(&page);
        page.root.connect_map(move |_| {
            if let Some(page) = weak.upgrade() {
                page.realize_stream();
            }
        });

        let weak = Rc::downgrade(&page);
        page.root.connect_unmap(move |_| {
            if let Some(page) = weak.upgrade() {
                page.unrealize_stream();
            }
        });

        page
    }

    fn realize_stream(self: &Rc<Self>) {
        if self.realized.get() {
            return;
        }
        let stream = self.media.borrow().as_ref().cloned();
        let Some(stream) = stream else {
            return;
        };
        let Some(surface) = self.root.native().and_then(|native| native.surface()) else {
            return;
        };
        stream.realize(&surface);
        self.realized.set(true);
    }

    fn unrealize_stream(&self) {
        if !self.realized.get() {
            return;
        }
        if let Some(stream) = self.media.borrow().as_ref() {
            stream.pause();
            if let Some(surface) = self.root.native().and_then(|native| native.surface()) {
                stream.unrealize(&surface);
            }
            self.realized.set(false);
        }
    }

    /// Snapshot the first rendered frame and keep it as this page's poster.
    fn capture_poster(self: &Rc<Self>, stream: &gtk::MediaFile) {
        if self.poster.borrow().is_some() {
            return;
        }

        let width = stream.intrinsic_width() as f64;
        let height = stream.intrinsic_height() as f64;
        if width <= 0.0 || height <= 0.0 {
            return;
        }

        let scale = (POSTER_MAX / width.max(height)).min(1.0);
        let snapshot = gtk::Snapshot::new();
        stream.snapshot(&snapshot, width * scale, height * scale);
        let Some(node) = snapshot.to_node() else {
            return;
        };
        let Some(renderer) = self.root.native().and_then(|native| native.renderer()) else {
            return;
        };
        let texture = renderer.render_texture(&node, None);

        store_video_poster(&self.path, &texture);

        *self.poster.borrow_mut() = Some(texture);
        self.button.set_visible(true);
    }

    /// Start loading the paused first frame. Called when the page becomes the
    /// current carousel page.
    pub(super) fn load(self: &Rc<Self>) {
        if self.media.borrow().is_some() {
            return;
        }

        if let Some(poster) = self.poster.borrow().as_ref() {
            self.picture.set_paintable(Some(poster));
        }
        self.button.set_visible(true);
        self.update_icon(false);
        self.spinner.set_visible(false);
        self.controls.set_visible(true);
        self.start_ticking();
        self.update_controls();

        let stream = gtk::MediaFile::for_filename(&self.path);
        stream.set_loop(false);

        let weak = Rc::downgrade(self);
        stream.connect_prepared_notify(move |stream| {
            let Some(page) = weak.upgrade() else {
                return;
            };
            if stream.is_prepared() {
                page.spinner.stop();
                page.spinner.set_visible(false);
                page.button.set_visible(stream.error().is_none());
                page.update_icon(stream.is_playing());
                page.update_controls();
            }
        });

        let weak = Rc::downgrade(self);
        stream.connect_playing_notify(move |stream| {
            if let Some(page) = weak.upgrade() {
                if stream.is_playing() {
                    page.spinner.stop();
                    page.spinner.set_visible(false);
                }
                page.update_icon(stream.is_playing());
                page.update_controls();
            }
        });

        let weak = Rc::downgrade(self);
        stream.connect_error_notify(move |stream| {
            if let Some(page) = weak.upgrade() {
                if stream.error().is_some() {
                    page.spinner.stop();
                    page.spinner.set_visible(false);
                    page.button.set_visible(false);
                    page.controls.set_visible(false);
                    page.stop_ticking();
                }
            }
        });

        let weak = Rc::downgrade(self);
        stream.connect_invalidate_contents(move |stream| {
            let Some(page) = weak.upgrade() else {
                return;
            };
            page.capture_poster(stream);
            if !page.showing_stream.get() {
                page.showing_stream.set(true);
                page.picture.set_paintable(Some(stream));
            }
        });

        stream.connect_ended_notify(move |stream| {
            if stream.is_ended() {
                stream.seek(0);
            }
        });

        // With a cached poster, keep showing it until the first real frame
        // arrives; without one, show the stream directly as before.
        if self.poster.borrow().is_some() {
            self.showing_stream.set(false);
        } else {
            self.picture.set_paintable(Some(&stream));
            self.showing_stream.set(true);
        }
        *self.media.borrow_mut() = Some(stream);
        self.realize_stream();
    }

    /// Stop playback and release the decoder when the page is left, leaving
    /// the poster frame visible.
    pub(super) fn unload(&self) {
        self.unrealize_stream();
        if let Some(stream) = self.media.borrow_mut().take() {
            stream.pause();
        }
        self.showing_stream.set(false);

        if let Some(poster) = self.poster.borrow().as_ref() {
            self.picture.set_paintable(Some(poster));
        } else {
            self.picture.set_paintable(None::<&gdk::Paintable>);
        }

        self.spinner.stop();
        self.spinner.set_visible(false);
        self.button.set_visible(false);
        self.stop_ticking();
        self.controls.set_visible(false);
        self.scrubbing.set(false);
        self.updating.set(false);
    }

    fn start_ticking(self: &Rc<Self>) {
        if self.tick.borrow().is_some() {
            return;
        }

        let weak = Rc::downgrade(self);
        let id = gtk::glib::timeout_add_local(Duration::from_millis(250), move || {
            let Some(page) = weak.upgrade() else {
                return gtk::glib::ControlFlow::Break;
            };
            if page.media.borrow().is_none() {
                page.tick.borrow_mut().take();
                return gtk::glib::ControlFlow::Break;
            }
            page.update_controls();
            gtk::glib::ControlFlow::Continue
        });
        *self.tick.borrow_mut() = Some(id);
    }

    fn stop_ticking(&self) {
        if let Some(id) = self.tick.borrow_mut().take() {
            id.remove();
        }
    }

    fn seek_to(&self, seconds: f64) {
        if let Some(stream) = self.media.borrow().as_ref() {
            stream.seek((seconds * 1_000_000.0).round() as i64);
        }
    }

    fn update_controls(&self) {
        let stream = self.media.borrow().as_ref().cloned();
        let Some(stream) = stream else {
            return;
        };

        let duration = stream.duration();
        let timestamp = stream.timestamp().max(0);
        let seekable = stream.is_seekable() && duration > 0;
        self.seek.set_sensitive(seekable);

        if seekable && !self.scrubbing.get() {
            self.updating.set(true);
            self.seek.set_range(0.0, duration as f64 / 1_000_000.0);
            self.seek.set_value(timestamp as f64 / 1_000_000.0);
            self.updating.set(false);
        }

        let duration_label = if duration > 0 {
            format_time(duration)
        } else {
            "--:--".to_string()
        };
        self.time_label
            .set_text(&format!("{} / {}", format_time(timestamp), duration_label));
        self.update_icon(stream.is_playing());
    }

    pub(super) fn toggle(self: &Rc<Self>) {
        let stream = self.media.borrow().as_ref().cloned();
        let Some(stream) = stream else {
            self.load();
            return;
        };
        if stream.is_playing() {
            stream.pause();
        } else {
            if !stream.is_prepared() {
                self.spinner.set_visible(true);
                self.spinner.start();
            }
            stream.play();
        }
    }

    fn update_icon(&self, playing: bool) {
        let (icon, tooltip) = if playing {
            ("media-playback-pause-symbolic", gettext("Pause"))
        } else {
            ("media-playback-start-symbolic", gettext("Play"))
        };
        self.button.set_icon_name(icon);
        self.button.set_tooltip_text(Some(&tooltip));
        self.button.set_visible(!playing);
        self.control_button.set_icon_name(icon);
        self.control_button.set_tooltip_text(Some(&tooltip));
    }
}


fn format_time(microseconds: i64) -> String {
    let total = (microseconds.max(0) / 1_000_000) as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

