// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use adw::prelude::*;
use gtk::gdk;

/// Small LRU cache of decoded textures, keyed by file path.
struct TextureCache {
    order: VecDeque<PathBuf>,
    textures: HashMap<PathBuf, gdk::Texture>,
    capacity: usize,
}


impl TextureCache {
    fn new(capacity: usize) -> Self {
        Self {
            order: VecDeque::new(),
            textures: HashMap::new(),
            capacity,
        }
    }

    fn get(&mut self, path: &Path) -> Option<gdk::Texture> {
        let texture = self.textures.get(path).cloned()?;
        self.order.retain(|entry| entry != path);
        self.order.push_back(path.to_path_buf());
        Some(texture)
    }

    fn insert(&mut self, path: PathBuf, texture: gdk::Texture) {
        self.textures.insert(path.clone(), texture);
        self.order.retain(|entry| entry != &path);
        self.order.push_back(path);
        while self.order.len() > self.capacity {
            if let Some(old) = self.order.pop_front() {
                self.textures.remove(&old);
            }
        }
    }

    fn remove(&mut self, path: &Path) {
        self.textures.remove(path);
        self.order.retain(|entry| entry != path);
    }
}


/// Return a square, cropped 48 px thumbnail from the persistent video poster.
pub(crate) fn cached_video_poster(path: &Path) -> Option<gdk::Texture> {
    let cache_path = poster_cache_path(path)?;
    crate::ui::square_texture(&cache_path, 48)
}


/// Keep a decoded poster in memory and on disk for the gallery and the
/// last-media thumbnail.
pub(crate) fn store_video_poster(path: &Path, texture: &gdk::Texture) {
    POSTER_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .insert(path.to_path_buf(), texture.clone())
    });

    if let Some(cache_path) = poster_cache_path(path) {
        if let Some(directory) = cache_path.parent() {
            let _ = std::fs::create_dir_all(directory);
        }
        let _ = texture.save_to_png(&cache_path);
    }
}


/// Drop the in-memory and persistent caches for a media file. Call before
/// deleting the file, while the metadata is still available.
pub(crate) fn remove_media_caches(path: &Path) {
    PHOTO_CACHE.with(|cache| cache.borrow_mut().remove(path));
    POSTER_CACHE.with(|cache| cache.borrow_mut().remove(path));
    if let Some(cache_path) = poster_cache_path(path) {
        let _ = std::fs::remove_file(cache_path);
    }
}


/// Persistent poster frame for a video, keyed on the file path and mtime.
pub(super) fn poster_cache_path(path: &Path) -> Option<PathBuf> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let seconds = modified.duration_since(UNIX_EPOCH).ok()?.as_secs();

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut hasher);
    seconds.hash(&mut hasher);

    Some(
        gtk::glib::user_cache_dir()
            .join("camera")
            .join("vidthumbs")
            .join(format!("{:016x}.png", hasher.finish())),
    )
}


thread_local! {
    static PHOTO_CACHE: RefCell<TextureCache> = RefCell::new(TextureCache::new(4));
    static POSTER_CACHE: RefCell<TextureCache> = RefCell::new(TextureCache::new(12));
}

pub(super) fn photo_cache_get(path: &Path) -> Option<gdk::Texture> {
    PHOTO_CACHE.with(|cache| cache.borrow_mut().get(path))
}

pub(super) fn photo_cache_insert(path: PathBuf, texture: gdk::Texture) {
    PHOTO_CACHE.with(|cache| cache.borrow_mut().insert(path, texture));
}

pub(super) fn poster_cache_get(path: &Path) -> Option<gdk::Texture> {
    POSTER_CACHE.with(|cache| cache.borrow_mut().get(path))
}
