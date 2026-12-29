// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

/// 3x3 composition grid, drawn over the preview image itself.
pub(super) fn draw_grid(cr: &gtk::cairo::Context, width: f64, height: f64) {
    for i in 1..3 {
        let x = width * i as f64 / 3.0;
        cr.move_to(x, 0.0);
        cr.line_to(x, height);
        let _ = cr.stroke();

        let y = height * i as f64 / 3.0;
        cr.move_to(0.0, y);
        cr.line_to(width, y);
        let _ = cr.stroke();
    }
}

fn draw_level_segments(cr: &gtk::cairo::Context, half: f64, gap: f64) {
    cr.move_to(-half, 0.0);
    cr.line_to(-gap, 0.0);
    let _ = cr.stroke();

    cr.move_to(gap, 0.0);
    cr.line_to(half, 0.0);
    let _ = cr.stroke();
}

/// FuriCam-style rotating level line. `angle` is the absolute roll angle from
/// the accelerometer; the line turns with the device and is green when within
/// 1.5° of horizontal in any of the four orientations.
pub(super) fn draw_level(cr: &gtk::cairo::Context, width: f64, height: f64, angle: f64) {
    let center_x = width / 2.0;
    let center_y = height / 2.0;
    let half = (width * 0.18).min(90.0);
    let gap = 6.0;

    let normalized = angle.rem_euclid(360.0);
    let nearest = (normalized / 90.0).round() * 90.0;
    let error = (normalized - nearest).abs();
    let level = error < 1.5 || (360.0 - error) < 1.5;

    let _ = cr.save();
    cr.translate(center_x, center_y);
    cr.rotate(angle.to_radians());

    cr.set_source_rgba(0.0, 0.0, 0.0, 0.35);
    cr.set_line_width(4.0);
    draw_level_segments(cr, half, gap);

    if level {
        cr.set_source_rgba(0.2, 0.82, 0.4, 0.95);
    } else {
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.65);
    }
    cr.set_line_width(2.0);
    draw_level_segments(cr, half, gap);

    let _ = cr.restore();
}

