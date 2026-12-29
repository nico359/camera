// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359
//
// Device orientation from iio-sensor-proxy.  The camera engine needs the
// device tilt to tag JPEG/video orientation; the preview can also use it to
// stay upright when the UI rotates.

use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;

pub struct DeviceRotation {
    proxy: Option<gio::DBusProxy>,
}

impl DeviceRotation {
    pub fn new() -> Self {
        let proxy = match gio::DBusProxy::for_bus_sync(
            gio::BusType::System,
            gio::DBusProxyFlags::NONE,
            None,
            "net.hadess.SensorProxy",
            "/net/hadess/SensorProxy",
            "net.hadess.SensorProxy",
            None::<&gio::Cancellable>,
        ) {
            Ok(proxy) => Some(proxy),
            Err(error) => {
                eprintln!("camera: iio-sensor-proxy unavailable: {error}");
                None
            }
        };

        if let Some(proxy) = &proxy {
            // Claim asynchronously; this runs on every start but must never
            // block the GTK main loop while waiting for the sensor service.
            proxy.call(
                "ClaimAccelerometer",
                None::<&glib::Variant>,
                gio::DBusCallFlags::NONE,
                1000,
                None::<&gio::Cancellable>,
                move |result| {
                    if let Err(error) = result {
                        eprintln!("camera: could not claim accelerometer: {error}");
                    }
                },
            );
        }

        Self { proxy }
    }

    /// Current device tilt from the proxy's property cache. GDBusProxy keeps
    /// the cache up to date from PropertiesChanged, so this is non-blocking
    /// and safe to poll from the UI thread.
    pub fn degrees(&self) -> i32 {
        self.proxy
            .as_ref()
            .and_then(|proxy| proxy.cached_property("AccelerometerOrientation"))
            .and_then(|value| value.str().map(parse_orientation))
            .unwrap_or(0)
    }
}

fn parse_orientation(orientation: &str) -> i32 {
    match orientation {
        "left-up" => 90,
        "bottom-up" => 180,
        "right-up" => 270,
        _ => 0,
    }
}

impl Default for DeviceRotation {
    fn default() -> Self {
        Self::new()
    }
}
