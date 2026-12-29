// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use gtk::gdk;
use image::ImageDecoder;

use crate::ui::zoom_picture::ZoomPicture;

use super::cache;
use super::PHOTO_MAX;


thread_local! {
    static DECODE_CALLBACKS: RefCell<HashMap<u64, Box<dyn FnOnce(Option<DecodedPhoto>)>>> =
        RefCell::new(HashMap::new());
    static NEXT_DECODE_ID: Cell<u64> = const { Cell::new(1) };
}

fn finish_photo_decode(id: u64, decoded: Option<DecodedPhoto>) {
    DECODE_CALLBACKS.with(|callbacks| {
        if let Some(callback) = callbacks.borrow_mut().remove(&id) {
            callback(decoded);
        }
    });
}

pub(super) struct DecodedPhoto {
    width: i32,
    height: i32,
    bytes: Vec<u8>,
}


/// Decode on a worker thread. Pure Rust, so it is safe to call from any
/// thread (gdk-pixbuf decoding from a sandboxed worker thread hangs).
fn decode_photo(path: PathBuf) -> Option<DecodedPhoto> {
    let reader = image::ImageReader::open(&path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = image::DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);

    let thumbnail = image.thumbnail(PHOTO_MAX as u32, PHOTO_MAX as u32);
    let rgba = thumbnail.to_rgba8();
    let (width, height) = rgba.dimensions();

    Some(DecodedPhoto {
        width: width as i32,
        height: height as i32,
        bytes: rgba.into_raw(),
    })
}


/// A photo page. The scaled texture is decoded lazily and kept in the shared
/// cache so returning to a page is instant.
pub(super) struct PhotoPage {
    pub(super) root: gtk::Overlay,
    picture: ZoomPicture,
    spinner: gtk::Spinner,
    path: PathBuf,
    loaded: Cell<bool>,
    loading: Cell<bool>,
}


impl PhotoPage {
    pub(super) fn new(path: &Path, back: Option<Rc<dyn Fn()>>, info: Rc<dyn Fn()>) -> Rc<Self> {
        let root = gtk::Overlay::new();
        root.add_css_class("gallery-page");
        root.set_hexpand(true);
        root.set_vexpand(true);

        let picture = ZoomPicture::new();
        if let Some(back) = back {
            picture.set_back_callback(back);
        }
        picture.set_info_callback(info);
        root.set_child(Some(&picture));

        let spinner = gtk::Spinner::new();
        spinner.set_halign(gtk::Align::Center);
        spinner.set_valign(gtk::Align::Center);
        spinner.set_size_request(48, 48);
        spinner.set_visible(false);
        root.add_overlay(&spinner);

        Rc::new(Self {
            root,
            picture,
            spinner,
            path: path.to_path_buf(),
            loaded: Cell::new(false),
            loading: Cell::new(false),
        })
    }

    pub(super) fn load(self: &Rc<Self>) {
        if self.loaded.get() {
            return;
        }

        if let Some(texture) = cache::photo_cache_get(&self.path) {
            self.picture.set_texture(Some(&texture));
            self.loaded.set(true);
            return;
        }

        if self.loading.replace(true) {
            return;
        }

        self.spinner.set_visible(true);
        self.spinner.start();

        let weak = Rc::downgrade(self);
        let id = NEXT_DECODE_ID.with(|next| {
            let id = next.get();
            next.set(id.wrapping_add(1).max(1));
            id
        });
        DECODE_CALLBACKS.with(|callbacks| {
            callbacks.borrow_mut().insert(
                id,
                Box::new(move |decoded| {
                    let Some(page) = weak.upgrade() else {
                        return;
                    };
                    page.loading.set(false);
                    page.spinner.stop();
                    page.spinner.set_visible(false);
                    if let Some(decoded) = decoded {
                        page.apply_decoded(decoded);
                    }
                }),
            );
        });

        let path = self.path.clone();
        std::thread::spawn(move || {
            let decoded = decode_photo(path);
            gtk::glib::idle_add_once(move || finish_photo_decode(id, decoded));
        });
    }

    fn apply_decoded(&self, decoded: DecodedPhoto) {
        let bytes = gtk::glib::Bytes::from(&decoded.bytes);
        let texture: gdk::Texture = gdk::MemoryTexture::new(
            decoded.width,
            decoded.height,
            gdk::MemoryFormat::R8g8b8a8,
            &bytes,
            decoded.width as usize * 4,
        )
        .upcast();
        cache::photo_cache_insert(self.path.clone(), texture.clone());
        self.picture.set_texture(Some(&texture));
        self.loaded.set(true);
    }

    pub(super) fn unload(&self) {
        if self.loaded.replace(false) {
            self.picture.clear();
        }
        self.spinner.stop();
        self.spinner.set_visible(false);
    }

    pub(super) fn zoom_in(&self) {
        self.picture.zoom_in();
    }

    pub(super) fn zoom_out(&self) {
        self.picture.zoom_out();
    }
}

