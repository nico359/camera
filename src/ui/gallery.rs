// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

//! Swipeable media viewer, pushed as a page inside the camera window.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gdk, gio};

use crate::media::{self, MediaKind};
use crate::window::CameraWindow;

mod cache;
mod photo;
mod video;

use cache::remove_media_caches;
pub(crate) use cache::{cached_video_poster, store_video_poster};
use photo::PhotoPage;
use video::VideoPage;

/// Photos are decoded to fit this box instead of holding a full-resolution
/// texture.  A 12 MP JPEG is ~48 MB as an RGBA texture; this keeps each page
/// in the low megabytes and makes swiping cheap.
const PHOTO_MAX: i32 = 1600;

/// Poster frames are only shown while a video prepares, so they stay small.
const POSTER_MAX: f64 = 1280.0;

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Media")
        .to_string()
}

/// Human-readable file size for the info sheet.
fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn info_callback(sheet: &adw::BottomSheet, container: &gtk::Box, path: &Path) -> Rc<dyn Fn()> {
    let sheet = sheet.clone();
    let container = container.clone();
    let path = path.to_path_buf();
    Rc::new(move || show_info_sheet(&sheet, &container, &path))
}

fn info_row(title: &str, subtitle: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(title);
    row.set_subtitle(subtitle);
    row.set_activatable(false);
    row
}

/// Fill and open the bottom info sheet for a photo or video.
fn show_info_sheet(sheet: &adw::BottomSheet, container: &gtk::Box, path: &Path) {
    let name = file_name(path);
    let metadata = std::fs::metadata(path).ok();
    let size = metadata.as_ref().map(|meta| meta.len()).unwrap_or(0);
    let modified = metadata
        .as_ref()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|duration| gtk::glib::DateTime::from_unix_local(duration.as_secs() as i64).ok())
        .and_then(|date| date.format("%Y-%m-%d %H:%M").ok())
        .map(|date| date.to_string())
        .unwrap_or_else(|| gettext("Unknown"));

    let is_video = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mp4"));
    let kind = if is_video {
        gettext("Video")
    } else {
        gettext("Photo")
    };
    let dimensions = if is_video {
        None
    } else {
        image::image_dimensions(path)
            .ok()
            .map(|(width, height)| format!("{width} × {height}"))
    };

    while let Some(child) = container.first_child() {
        container.remove(&child);
    }

    let group = adw::PreferencesGroup::new();
    group.set_title(&gettext("Details"));
    group.add(&info_row(&gettext("Name"), &name));
    group.add(&info_row(&gettext("Type"), &kind));
    if let Some(dimensions) = dimensions.as_deref() {
        group.add(&info_row(&gettext("Dimensions"), dimensions));
    }
    group.add(&info_row(&gettext("Size"), &format_size(size)));
    group.add(&info_row(&gettext("Modified"), &modified));
    group.add(&info_row(&gettext("Location"), &path.to_string_lossy()));
    container.append(&group);
    sheet.set_open(true);
}
















fn page_box() -> gtk::Box {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.add_css_class("gallery-page");
    page.set_hexpand(true);
    page.set_vexpand(true);
    page
}

enum PageMedia {
    Photo(Rc<PhotoPage>),
    Video(Rc<VideoPage>),
    Empty,
}

struct PageEntry {
    widget: gtk::Box,
    path: Option<PathBuf>,
    kind: Option<MediaKind>,
    back: Option<Rc<dyn Fn()>>,
    info: Rc<dyn Fn()>,
    media: RefCell<PageMedia>,
}

impl PageEntry {
    fn pending(
        path: &Path,
        kind: MediaKind,
        back: Option<Rc<dyn Fn()>>,
        info: Rc<dyn Fn()>,
    ) -> Self {
        Self {
            widget: page_box(),
            path: Some(path.to_path_buf()),
            kind: Some(kind),
            back,
            info,
            media: RefCell::new(PageMedia::Empty),
        }
    }

    fn empty(widget: gtk::Box) -> Self {
        Self {
            widget,
            path: None,
            kind: None,
            back: None,
            info: Rc::new(|| {}),
            media: RefCell::new(PageMedia::Empty),
        }
    }

    fn photo(&self) -> Option<Rc<PhotoPage>> {
        if !matches!(self.kind, Some(MediaKind::Photo)) {
            return None;
        }
        let mut media = self.media.borrow_mut();
        if let PageMedia::Photo(photo) = &*media {
            return Some(Rc::clone(photo));
        }
        if !matches!(*media, PageMedia::Empty) {
            return None;
        }
        let path = self.path.as_deref()?;
        let photo = PhotoPage::new(path, self.back.clone(), Rc::clone(&self.info));
        self.widget.append(&photo.root);
        *media = PageMedia::Photo(Rc::clone(&photo));
        Some(photo)
    }

    fn video(&self) -> Option<Rc<VideoPage>> {
        if !matches!(self.kind, Some(MediaKind::Video)) {
            return None;
        }
        let mut media = self.media.borrow_mut();
        if let PageMedia::Video(video) = &*media {
            return Some(Rc::clone(video));
        }
        if !matches!(*media, PageMedia::Empty) {
            return None;
        }
        let path = self.path.as_deref()?;
        let video = VideoPage::new(path, Rc::clone(&self.info));
        self.widget.append(&video.root);
        *media = PageMedia::Video(Rc::clone(&video));
        Some(video)
    }

    fn load(&self) {
        match self.kind {
            Some(MediaKind::Photo) => {
                if let Some(photo) = self.photo() {
                    photo.load();
                }
            }
            Some(MediaKind::Video) => {
                if let Some(video) = self.video() {
                    video.load();
                }
            }
            None => {}
        }
    }

    fn unload(&self) {
        match &*self.media.borrow() {
            PageMedia::Photo(photo) => photo.unload(),
            PageMedia::Video(video) => video.unload(),
            PageMedia::Empty => {}
        }
    }

    /// Warm a neighbouring photo while the carousel is idle. Videos are not
    /// prefetched so only one decoder ever runs.
    fn prefetch(&self) {
        if matches!(self.kind, Some(MediaKind::Photo)) {
            if let Some(photo) = self.photo() {
                photo.load();
            }
        }
    }

    fn needs_poster_warmup(&self) -> bool {
        if !matches!(self.kind, Some(MediaKind::Video)) {
            return false;
        }
        match &*self.media.borrow() {
            PageMedia::Video(video) => video.poster.borrow().is_none(),
            PageMedia::Empty => self.path.as_deref().is_some_and(|path| {
                !cache::poster_cache_path(path).is_some_and(|cached| cached.exists())
            }),
            PageMedia::Photo(_) => false,
        }
    }

    fn video_for_poster(&self) -> Option<Rc<VideoPage>> {
        if !matches!(self.kind, Some(MediaKind::Video)) {
            return None;
        }
        let video = self.video()?;
        if video.poster.borrow().is_some() {
            return None;
        }
        Some(video)
    }
}

/// Warm the neighbouring photos. Decoding happens on worker threads, so this
/// is safe to call while the carousel is still moving.
fn prefetch_neighbors(entries: &[PageEntry], index: usize) {
    if let Some(entry) = index.checked_sub(1).and_then(|i| entries.get(i)) {
        entry.prefetch();
    }
    if let Some(entry) = entries.get(index + 1) {
        entry.prefetch();
    }
}

struct WarmVideo {
    index: usize,
    video: Rc<VideoPage>,
    started: Instant,
}

/// Generate missing video posters in the background, one decoder at a time and
/// nearest page first. Mirrors FuriCam's thumbnail queue.
fn start_poster_prewarm(
    carousel: adw::Carousel,
    entries: Rc<RefCell<Vec<PageEntry>>>,
    first: usize,
) -> Rc<RefCell<Option<gtk::glib::SourceId>>> {
    let mut indices: Vec<usize> = entries
        .borrow()
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| entry.needs_poster_warmup().then_some(index))
        .collect();
    indices.sort_by_key(|index| index.abs_diff(first));

    let queue = Rc::new(RefCell::new(VecDeque::from(indices)));
    let warming: Rc<RefCell<Option<WarmVideo>>> = Rc::new(RefCell::new(None));
    let tick: Rc<RefCell<Option<gtk::glib::SourceId>>> = Rc::new(RefCell::new(None));

    let tick_cb = Rc::clone(&tick);
    let id = gtk::glib::timeout_add_local(Duration::from_millis(300), move || {
        let current = carousel.position().round().max(0.0) as usize;

        let warm = { warming.borrow_mut().take() };
        if let Some(warm) = warm {
            let done = warm.video.poster.borrow().is_some()
                || warm.started.elapsed() > Duration::from_secs(4);
            if !done {
                *warming.borrow_mut() = Some(warm);
                return gtk::glib::ControlFlow::Continue;
            }
            if current != warm.index {
                warm.video.unload();
            }
        }

        loop {
            let next = { queue.borrow_mut().pop_front() };
            let Some(index) = next else {
                tick_cb.borrow_mut().take();
                return gtk::glib::ControlFlow::Break;
            };
            if index == current {
                continue;
            }
            let video = {
                let entries = entries.borrow();
                entries.get(index).and_then(PageEntry::video_for_poster)
            };
            let Some(video) = video else {
                continue;
            };

            video.load();
            *warming.borrow_mut() = Some(WarmVideo {
                index,
                video: Rc::clone(&video),
                started: Instant::now(),
            });
            return gtk::glib::ControlFlow::Continue;
        }
    });
    *tick.borrow_mut() = Some(id);
    tick
}

/// The navigation view's internal swipe tracker is a capture-phase drag
/// gesture that claims horizontal drags even when they start in the middle of
/// a zoomed photo. Keep it disabled and provide a wider left-edge swipe below;
/// the navigation page still has its standard Back button and Escape shortcut.
fn disable_navigation_swipe(navigation: &adw::NavigationView) {
    let controllers = navigation.observe_controllers();
    for index in 0..controllers.n_items() {
        let Some(controller) = controllers.item(index) else {
            continue;
        };
        let Ok(controller) = controller.downcast::<gtk::EventController>() else {
            continue;
        };
        if controller.is::<gtk::GestureDrag>() || controller.is::<gtk::EventControllerScroll>() {
            controller.set_propagation_phase(gtk::PropagationPhase::None);
        }
    }
}

pub fn present(parent: &CameraWindow) {
    let navigation = parent.navigation_view();
    if navigation.find_page("gallery").is_some() {
        return;
    }
    let page = build_gallery(parent, 0);
    navigation.push(&page);
}

fn build_gallery(parent: &CameraWindow, start_index: usize) -> adw::NavigationPage {
    let navigation = parent.navigation_view();
    disable_navigation_swipe(&navigation);

    let items = Rc::new(RefCell::new(media::scan_media()));

    let info_sheet = adw::BottomSheet::new();
    info_sheet.set_show_drag_handle(true);

    let info_container = gtk::Box::new(gtk::Orientation::Vertical, 0);
    info_container.set_margin_start(18);
    info_container.set_margin_end(18);
    info_container.set_margin_top(6);
    info_container.set_margin_bottom(18);

    let info_scroller = gtk::ScrolledWindow::new();
    info_scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    info_scroller.set_child(Some(&info_container));
    info_scroller.set_vexpand(true);

    let info_title = gtk::Label::new(Some(&gettext("Info")));
    info_title.add_css_class("title-3");
    info_title.set_hexpand(true);
    info_title.set_xalign(0.0);

    let info_close = gtk::Button::from_icon_name("window-close-symbolic");
    info_close.add_css_class("flat");
    info_close.set_tooltip_text(Some(&gettext("Close")));
    let close_sheet = info_sheet.clone();
    info_close.connect_clicked(move |_| close_sheet.set_open(false));

    let info_header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    info_header.set_margin_start(18);
    info_header.set_margin_end(18);
    info_header.set_margin_top(12);
    info_header.set_margin_bottom(6);
    info_header.append(&info_title);
    info_header.append(&info_close);

    let info_view = gtk::Box::new(gtk::Orientation::Vertical, 0);
    info_view.append(&info_header);
    info_view.append(&info_scroller);
    info_view.set_height_request(420);
    info_sheet.set_sheet(Some(&info_view));

    let header = adw::HeaderBar::new();

    let title = adw::WindowTitle::new(&gettext("Gallery"), "");
    header.set_title_widget(Some(&title));

    let external = gtk::Button::new();
    external.set_child(Some(&gtk::Image::from_resource(
        "/io/github/nico359/camera/icons/open-external-symbolic.svg",
    )));
    external.set_tooltip_text(Some(&gettext("Open Externally")));
    external.add_css_class("flat");
    header.pack_end(&external);

    let has_items = !items.borrow().is_empty();
    let delete = gtk::Button::from_icon_name("user-trash-symbolic");
    delete.set_tooltip_text(Some(&gettext("Move to Trash")));
    delete.add_css_class("flat");
    delete.set_visible(has_items);
    header.pack_end(&delete);

    let info = gtk::Button::from_icon_name("help-about-symbolic");
    info.set_tooltip_text(Some(&gettext("Info")));
    info.add_css_class("flat");
    info.set_visible(has_items);
    header.pack_end(&info);

    let carousel = adw::Carousel::new();
    carousel.set_hexpand(true);
    carousel.set_vexpand(true);
    carousel.set_allow_mouse_drag(true);
    // One page per swipe. Long swipes skipped several photos at once and made
    // the gallery feel unpredictable compared with FuriCam.
    carousel.set_allow_long_swipes(false);
    carousel.set_interactive(true);
    carousel.set_focusable(true);

    let mut entries: Vec<PageEntry> = Vec::new();

    if !has_items {
        let empty = gtk::Label::new(Some(&gettext("No photos or videos yet")));
        empty.add_css_class("title-2");
        empty.add_css_class("dim-label");
        empty.set_halign(gtk::Align::Center);
        empty.set_valign(gtk::Align::Center);
        empty.set_hexpand(true);
        empty.set_vexpand(true);

        let page = page_box();
        page.append(&empty);
        carousel.append(&page);
        entries.push(PageEntry::empty(page));
    } else {
        let items_ref = items.borrow();
        let carousel_back = carousel.downgrade();
        let navigation_back = navigation.downgrade();
        for item in items_ref.iter() {
            let back = (item.kind == MediaKind::Photo).then(|| {
                let carousel = carousel_back.clone();
                let navigation = navigation_back.clone();
                Rc::new(move || {
                    let at_newest = carousel
                        .upgrade()
                        .is_some_and(|carousel| carousel.position().round().max(0.0) as usize == 0);
                    if at_newest {
                        if let Some(navigation) = navigation.upgrade() {
                            navigation.pop();
                        }
                    }
                }) as Rc<dyn Fn()>
            });
            let entry = PageEntry::pending(
                &item.path,
                item.kind,
                back,
                info_callback(&info_sheet, &info_container, &item.path),
            );
            carousel.append(&entry.widget);
            entries.push(entry);
        }
    }

    let entries = Rc::new(RefCell::new(entries));

    let first = start_index.min(entries.borrow().len().saturating_sub(1));

    let pager = gtk::Label::new(None);
    pager.add_css_class("gallery-pager");
    pager.set_halign(gtk::Align::Center);
    pager.set_margin_top(6);
    pager.set_margin_bottom(10);
    pager.set_visible(items.borrow().len() > 1);
    if items.borrow().len() > 1 {
        pager.set_label(&format!(
            "{} / {}",
            first + 1,
            items.borrow().len()
        ));
    }

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.add_css_class("gallery-viewer");
    content.append(&carousel);
    content.append(&pager);

    let toast = adw::ToastOverlay::new();
    toast.set_child(Some(&content));

    info_sheet.set_content(Some(&toast));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&info_sheet));

    let page = adw::NavigationPage::new(&toolbar, &gettext("Gallery"));
    page.set_tag(Some("gallery"));
    // The navigation view's swipe tracker is disabled below so it cannot steal
    // pans; keep its standard Back button and Escape shortcut.

    let current = Rc::new(RefCell::new(None));

    let update_page: Rc<dyn Fn(usize)> = {
        let items = Rc::clone(&items);
        let entries = Rc::clone(&entries);
        let title = title.clone();
        let current = Rc::clone(&current);
        let pager = pager.clone();
        Rc::new(move |index| {
            let items_ref = items.borrow();
            let total = items_ref.len();
            if total == 0 {
                return;
            }
            let index = index.min(total - 1);
            pager.set_visible(total > 1);
            if total > 1 {
                pager.set_label(&format!("{} / {}", index + 1, total));
            } else {
                pager.set_label("");
            }
            if let Some(item) = items_ref.get(index) {
                title.set_subtitle(&file_name(&item.path));
                *current.borrow_mut() = Some(item.path.clone());
            }

            let entries_ref = entries.borrow();
            for (page, entry) in entries_ref.iter().enumerate() {
                if page == index {
                    entry.load();
                } else {
                    entry.unload();
                }
            }
            prefetch_neighbors(entries_ref.as_slice(), index);
        })
    };

    update_page(first);
    // Warm the next few photos while the first one decodes.
    {
        let entries_ref = entries.borrow();
        for entry in entries_ref.iter().skip(first + 1).take(2) {
            entry.prefetch();
        }
    }

    let carousel_focus = carousel.clone();
    let page_changed = Rc::clone(&update_page);
    carousel.connect_page_changed(move |_, index| {
        carousel_focus.grab_focus();
        page_changed(index as usize);
    });

    let delete_action: Rc<dyn Fn()> = {
        let action_carousel = carousel.clone();
        let action_items = Rc::clone(&items);
        let action_entries = Rc::clone(&entries);
        let action_update_page = Rc::clone(&update_page);
        let action_navigation = navigation.clone();
        let action_parent = parent.clone();
        let action_toast = toast.clone();
        Rc::new(move || {
            let index = action_carousel.position().round().max(0.0) as usize;
            let Some((path, name)) = action_items
                .borrow()
                .get(index)
                .map(|item| (item.path.clone(), file_name(&item.path)))
            else {
                return;
            };
            let dialog = adw::AlertDialog::new(
                Some(&gettext("Move to Trash?")),
                Some(&format!(
                    "{}: {}",
                    gettext("The item will be moved to the trash and can be restored."),
                    name
                )),
            );
            dialog.add_response("cancel", &gettext("Cancel"));
            dialog.add_response("trash", &gettext("Move to Trash"));
            dialog.set_response_appearance("trash", adw::ResponseAppearance::Destructive);
            dialog.set_default_response(Some("cancel"));
            dialog.set_close_response("cancel");

            let path_for_find = path.clone();
            let items = Rc::clone(&action_items);
            let entries = Rc::clone(&action_entries);
            let carousel = action_carousel.clone();
            let update_page = Rc::clone(&action_update_page);
            let navigation = action_navigation.clone();
            let parent = action_parent.clone();
            let toast = action_toast.clone();
            dialog.connect_response(None, move |_, response| {
                if response != "trash" {
                    return;
                }

                remove_media_caches(&path);
                if let Err(error) = gio::File::for_path(&path).trash(None::<&gio::Cancellable>) {
                    toast.add_toast(adw::Toast::new(&format!(
                        "{}: {error}",
                        gettext("Could not move media to Trash")
                    )));
                    return;
                }

                parent.refresh_latest_media();
                let actual_index = items
                    .borrow()
                    .iter()
                    .position(|item| item.path == path_for_find)
                    .unwrap_or(index);
                let remaining = {
                    let mut items_ref = items.borrow_mut();
                    if actual_index < items_ref.len() {
                        items_ref.remove(actual_index);
                    }
                    items_ref.len()
                };

                if remaining == 0 {
                    if let Some(entry) = entries.borrow_mut().pop() {
                        entry.unload();
                    }
                    let new_page = build_gallery(&parent, 0);

                    // AdwNavigationView::replace() drops every remove-on-pop page
                    // that is not passed to it, including the camera page the
                    // gallery sits on, leaving the rebuilt page without a Back
                    // button. Keep the rest of the stack (normally just the
                    // camera) and replace only the gallery page.
                    let stack = navigation.navigation_stack();
                    let mut pages = Vec::new();
                    for index in 0..stack.n_items() {
                        let Some(page) = stack
                            .item(index)
                            .and_then(|item| item.downcast::<adw::NavigationPage>().ok())
                        else {
                            continue;
                        };
                        if page.tag().as_deref() != Some("gallery") {
                            pages.push(page);
                        }
                    }
                    pages.push(new_page);
                    navigation.replace(&pages);
                    return;
                }

                let removed = {
                    let mut entries_ref = entries.borrow_mut();
                    if actual_index < entries_ref.len() {
                        Some(entries_ref.remove(actual_index))
                    } else {
                        None
                    }
                };
                if let Some(entry) = removed {
                    entry.unload();
                    carousel.remove(&entry.widget);
                }

                let new_index = actual_index.min(remaining - 1);
                let target_widget = entries
                    .borrow()
                    .get(new_index)
                    .map(|entry| entry.widget.clone());
                if let Some(widget) = target_widget {
                    carousel.scroll_to(&widget, false);
                }
                update_page(new_index);
            });
            dialog.present(Some(&action_parent));
        })
    };

    let entries_cb = Rc::clone(&entries);
    let carousel_cb = carousel.clone();
    let delete_keys = Rc::clone(&delete_action);
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, keyval, _, _| {
        // Let focused header buttons and video controls handle their own keys.
        if !carousel_cb.has_focus() {
            return gtk::glib::Propagation::Proceed;
        }

        let current = carousel_cb.position().round().max(0.0) as usize;

        if matches!(keyval, gdk::Key::Delete | gdk::Key::BackSpace) {
            delete_keys();
            return gtk::glib::Propagation::Stop;
        }

        if matches!(keyval, gdk::Key::space | gdk::Key::Return) {
            if let Some(entry) = entries_cb.borrow().get(current) {
                if let Some(video) = entry.video() {
                    video.toggle();
                }
            }
            return gtk::glib::Propagation::Stop;
        }

        if matches!(keyval, gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add) {
            if let Some(entry) = entries_cb.borrow().get(current) {
                if let Some(photo) = entry.photo() {
                    photo.zoom_in();
                }
            }
            return gtk::glib::Propagation::Stop;
        }

        if matches!(keyval, gdk::Key::minus | gdk::Key::KP_Subtract) {
            if let Some(entry) = entries_cb.borrow().get(current) {
                if let Some(photo) = entry.photo() {
                    photo.zoom_out();
                }
            }
            return gtk::glib::Propagation::Stop;
        }

        let target = if keyval == gdk::Key::Left {
            current.checked_sub(1)
        } else if keyval == gdk::Key::Right {
            (current + 1 < entries_cb.borrow().len()).then_some(current + 1)
        } else {
            None
        };

        let Some(target) = target else {
            return gtk::glib::Propagation::Proceed;
        };
        let target_widget = entries_cb
            .borrow()
            .get(target)
            .map(|entry| entry.widget.clone());
        if let Some(widget) = target_widget {
            carousel_cb.scroll_to(&widget, true);
        }
        gtk::glib::Propagation::Stop
    });
    toolbar.add_controller(keys);

    let carousel_focus = carousel.clone();
    let carousel_start = carousel.clone();
    let start_widget = entries.borrow()[first].widget.clone();
    let initial_scroll = Rc::new(Cell::new(false));
    toolbar.connect_map(move |_| {
        carousel_focus.grab_focus();
        if !initial_scroll.replace(true) {
            carousel_start.scroll_to(&start_widget, false);
        }
    });

    let info_sheet_cb = info_sheet.clone();
    let info_container_cb = info_container.clone();
    let current_info = Rc::clone(&current);
    info.connect_clicked(move |_| {
        if let Some(path) = current_info.borrow().clone() {
            show_info_sheet(&info_sheet_cb, &info_container_cb, &path);
        }
    });

    let current_cb = Rc::clone(&current);
    let parent_cb = parent.downgrade();
    let toast_cb = toast.clone();
    external.connect_clicked(move |_| {
        let Some(path) = current_cb.borrow().clone() else {
            return;
        };
        let Some(parent) = parent_cb.upgrade() else {
            return;
        };
        let settings = gio::Settings::new("io.github.nico359.camera");
        let ask = settings.boolean("open-with-dialog");
        let toast = toast_cb.clone();
        media::launch_external(&parent, &path, ask, move |error| {
            toast.add_toast(adw::Toast::new(&format!(
                "{}: {error}",
                gettext("Could not open media")
            )));
        });
    });

    let delete_click = Rc::clone(&delete_action);
    delete.connect_clicked(move |_| delete_click());

    let warm_tick = start_poster_prewarm(carousel.clone(), Rc::clone(&entries), first);
    toolbar.connect_unmap(move |_| {
        if let Some(id) = warm_tick.borrow_mut().take() {
            id.remove();
        }
    });

    page
}
