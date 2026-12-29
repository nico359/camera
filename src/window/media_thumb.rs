// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

use super::*;

/// Render one decoded video frame at up to `max_size` on its longest edge.
fn snapshot_media(
    stream: &gtk::MediaFile,
    max_size: f64,
    renderer: &gtk::gsk::Renderer,
) -> Option<gtk::gdk::Texture> {
    let width = stream.intrinsic_width() as f64;
    let height = stream.intrinsic_height() as f64;
    if width <= 0.0 || height <= 0.0 {
        return None;
    }

    let scale = (max_size / width.max(height)).min(1.0);
    let snapshot = gtk::Snapshot::new();
    stream.snapshot(&snapshot, width * scale, height * scale);
    let node = snapshot.to_node()?;
    Some(renderer.render_texture(&node, None))
}

/// Render a square, centre-cropped video frame for the last-media thumbnail.
fn snapshot_media_square(
    stream: &gtk::MediaFile,
    size: f64,
    renderer: &gtk::gsk::Renderer,
) -> Option<gtk::gdk::Texture> {
    let width = stream.intrinsic_width() as f64;
    let height = stream.intrinsic_height() as f64;
    if width <= 0.0 || height <= 0.0 {
        return None;
    }

    // Cover the square, then crop the overflow.
    let scale = (size / width).max(size / height);
    let draw_width = width * scale;
    let draw_height = height * scale;
    let snapshot = gtk::Snapshot::new();
    snapshot.push_clip(&gtk::graphene::Rect::new(
        0.0,
        0.0,
        size as f32,
        size as f32,
    ));
    snapshot.translate(&gtk::graphene::Point::new(
        ((size - draw_width) / 2.0) as f32,
        ((size - draw_height) / 2.0) as f32,
    ));
    stream.snapshot(&snapshot, draw_width, draw_height);
    snapshot.pop();
    let node = snapshot.to_node()?;
    Some(renderer.render_texture(&node, None))
}

impl CameraWindow {
    pub(super) fn update_media_thumbnail(&self, path: &Path) {
        let is_video = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mp4"));

        if let Some(media) = self.imp().last_video_media.borrow_mut().take() {
            media.pause();
            self.imp()
                .last_video_picture
                .set_paintable(None::<&gtk::gdk::Paintable>);
        }

        if is_video {
            if let Some(texture) = crate::ui::gallery::cached_video_poster(path) {
                self.imp().last_video_picture.set_paintable(Some(&texture));
                self.imp()
                    .last_media_stack
                    .set_visible_child(&self.imp().last_video_picture.get());
            } else {
                // Show the film icon until the first frame has been decoded.
                self.imp()
                    .last_media_stack
                    .set_visible_child(&self.imp().last_video_icon.get());
                self.start_video_thumbnail(path);
            }
            self.imp().last_photo_button.set_visible(true);
            return;
        }

        match crate::ui::square_texture(path, 48) {
            Some(texture) => {
                self.imp().last_photo_picture.set_paintable(Some(&texture));
                self.imp()
                    .last_media_stack
                    .set_visible_child(&self.imp().last_photo_picture.get());
                self.imp().last_photo_button.set_visible(true);
            }
            None => eprintln!("thumbnail for {} could not be loaded", path.display()),
        }
    }

    /// Decode the first frame of a video that has no cached poster yet, then
    /// cache it for the gallery and show a small cropped thumbnail.
    pub(super) fn start_video_thumbnail(&self, path: &Path) {
        let Some(surface) = self.native().and_then(|native| native.surface()) else {
            return;
        };

        let media = gtk::MediaFile::for_filename(path);
        media.set_loop(false);

        let path = path.to_path_buf();
        let weak = self.downgrade();
        media.connect_invalidate_contents(move |stream| {
            let Some(window) = weak.upgrade() else {
                return;
            };
            let imp = window.imp();
            // Taking the media also makes this run only for the current video.
            let Some(media) = imp.last_video_media.borrow_mut().take() else {
                return;
            };
            let Some(native) = window.native() else {
                return;
            };
            let Some(renderer) = native.renderer() else {
                return;
            };

            if let Some(texture) = snapshot_media_square(stream, 48.0, &renderer) {
                imp.last_video_picture.set_paintable(Some(&texture));
                imp.last_media_stack
                    .set_visible_child(&imp.last_video_picture.get());
            }
            if let Some(poster) = snapshot_media(stream, 1280.0, &renderer) {
                crate::ui::gallery::store_video_poster(&path, &poster);
            }

            media.pause();
        });

        // Keep the stream alive until the first frame arrives.
        *self.imp().last_video_media.borrow_mut() = Some(media.clone());
        media.realize(&surface);
        media.pause();
    }

    pub(super) fn load_latest_media(&self) {
        if let Some(path) = crate::media::latest_media() {
            self.update_media_thumbnail(&path);
        } else {
            if let Some(media) = self.imp().last_video_media.borrow_mut().take() {
                media.pause();
            }
            self.imp()
                .last_photo_picture
                .set_paintable(None::<&gtk::gdk::Paintable>);
            self.imp()
                .last_video_picture
                .set_paintable(None::<&gtk::gdk::Paintable>);
            self.imp()
                .last_media_stack
                .set_visible_child(&self.imp().last_video_icon.get());
            self.imp().last_photo_button.set_visible(false);
        }
    }

    pub(crate) fn refresh_latest_media(&self) {
        self.load_latest_media();
    }

}
