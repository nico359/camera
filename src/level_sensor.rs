// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

//! Raw accelerometer access for the camera level.
//!
//! iio-sensor-proxy only exposes a coarse orientation/tilt string, so the
//! level uses the SensorFW accelerometer service FuriCam uses on FuriOS.  It
//! polls `xyz` at ~30 Hz while enabled and reports the absolute roll angle in
//! degrees.
//!
//! SensorFW creates the per-sensor D-Bus object lazily: a client must call
//! `SensorManager.loadPlugin` and `SensorManager.requestSensor` before
//! `/SensorManager/accelerometersensor` exists.  The returned session ID is
//! then used for start/stop and must be released when the level is disabled.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;
use gtk::glib::variant::ToVariant;

const SERVICE: &str = "com.nokia.SensorService";
const MANAGER_OBJECT: &str = "/SensorManager";
const MANAGER_INTERFACE: &str = "local.SensorManager";
const SENSOR_ID: &str = "accelerometersensor";
const OBJECT: &str = "/SensorManager/accelerometersensor";
const INTERFACE: &str = "local.AccelerometerSensor";

pub struct LevelSensor {
    inner: Rc<Inner>,
    timeout: RefCell<Option<glib::SourceId>>,
}

struct Inner {
    manager: Option<gio::DBusProxy>,
    sensor: RefCell<Option<gio::DBusProxy>>,
    session_id: Cell<i32>,
    pid: i64,
    pending: Cell<bool>,
    active: Cell<bool>,
    callback: Box<dyn Fn(f64)>,
}

impl LevelSensor {
    pub fn new(callback: impl Fn(f64) + 'static) -> Self {
        let manager = match gio::DBusProxy::for_bus_sync(
            gio::BusType::System,
            gio::DBusProxyFlags::NONE,
            None,
            SERVICE,
            MANAGER_OBJECT,
            MANAGER_INTERFACE,
            None::<&gio::Cancellable>,
        ) {
            Ok(proxy) => Some(proxy),
            Err(error) => {
                eprintln!("camera: SensorFW sensor manager unavailable: {error}");
                None
            }
        };

        Self {
            inner: Rc::new(Inner {
                manager,
                sensor: RefCell::new(None),
                session_id: Cell::new(-1),
                pid: std::process::id() as i64,
                pending: Cell::new(false),
                active: Cell::new(false),
                callback: Box::new(callback),
            }),
            timeout: RefCell::new(None),
        }
    }

    /// Load the accelerometer plugin and start a fresh SensorFW session.
    /// Returns the sensor proxy and session ID on success.
    fn open_session(&self) -> Option<(gio::DBusProxy, i32)> {
        let manager = self.inner.manager.as_ref()?;
        let timeout = 500;

        if let Err(error) = manager.call_sync(
            "loadPlugin",
            Some(&(SENSOR_ID,).to_variant()),
            gio::DBusCallFlags::NONE,
            timeout,
            None::<&gio::Cancellable>,
        ) {
            eprintln!("camera: could not load SensorFW accelerometer plugin: {error}");
            return None;
        }

        let request = manager
            .call_sync(
                "requestSensor",
                Some(&(SENSOR_ID, self.inner.pid).to_variant()),
                gio::DBusCallFlags::NONE,
                timeout,
                None::<&gio::Cancellable>,
            )
            .ok()
            .and_then(|reply| reply.get::<(i32,)>())
            .map(|(session_id,)| session_id)
            .filter(|session_id| *session_id >= 0);

        let Some(session_id) = request else {
            eprintln!("camera: could not request SensorFW accelerometer session");
            return None;
        };

        let sensor = gio::DBusProxy::for_bus_sync(
            gio::BusType::System,
            gio::DBusProxyFlags::NONE,
            None,
            SERVICE,
            OBJECT,
            INTERFACE,
            None::<&gio::Cancellable>,
        );
        let sensor = match sensor {
            Ok(proxy) => proxy,
            Err(error) => {
                eprintln!("camera: SensorFW accelerometer proxy unavailable: {error}");
                self.release_session(session_id);
                return None;
            }
        };

        if let Err(error) = sensor.call_sync(
            "start",
            Some(&(session_id,).to_variant()),
            gio::DBusCallFlags::NONE,
            timeout,
            None::<&gio::Cancellable>,
        ) {
            eprintln!("camera: could not start SensorFW accelerometer: {error}");
            self.release_session(session_id);
            return None;
        }

        let _ = sensor.call_sync(
            "setInterval",
            Some(&(session_id, 33_i32).to_variant()),
            gio::DBusCallFlags::NONE,
            timeout,
            None::<&gio::Cancellable>,
        );

        Some((sensor, session_id))
    }

    fn release_session(&self, session_id: i32) {
        if let Some(sensor) = self.inner.sensor.borrow().as_ref() {
            if let Err(error) = sensor.call_sync(
                "stop",
                Some(&(session_id,).to_variant()),
                gio::DBusCallFlags::NONE,
                500,
                None::<&gio::Cancellable>,
            ) {
                eprintln!("camera: could not stop SensorFW accelerometer: {error}");
            }
        }
        if let Some(manager) = self.inner.manager.as_ref() {
            let _ = manager.call_sync(
                "releaseSensor",
                Some(&(SENSOR_ID, session_id, self.inner.pid).to_variant()),
                gio::DBusCallFlags::NONE,
                500,
                None::<&gio::Cancellable>,
            );
        }
    }

    pub fn set_active(&self, active: bool) {
        if active == self.inner.active.get() {
            return;
        }

        if active {
            let Some((proxy, session_id)) = self.open_session() else {
                return;
            };
            *self.inner.sensor.borrow_mut() = Some(proxy.clone());
            self.inner.session_id.set(session_id);
            self.inner.active.set(true);

            let inner = Rc::clone(&self.inner);
            let id = glib::timeout_add_local(Duration::from_millis(33), move || {
                if !inner.active.get() {
                    return glib::ControlFlow::Break;
                }
                if inner.pending.get() {
                    return glib::ControlFlow::Continue;
                }
                let Some(proxy) = inner.sensor.borrow().as_ref().cloned() else {
                    return glib::ControlFlow::Break;
                };

                inner.pending.set(true);
                let callback_inner = Rc::clone(&inner);
                proxy.call(
                    "org.freedesktop.DBus.Properties.Get",
                    Some(&(INTERFACE, "xyz").to_variant()),
                    gio::DBusCallFlags::NONE,
                    200,
                    None::<&gio::Cancellable>,
                    move |result| {
                        callback_inner.pending.set(false);
                        if !callback_inner.active.get() {
                            return;
                        }
                        let Ok(reply) = result else {
                            return;
                        };
                        let Some((value,)) = reply.get::<(glib::Variant,)>() else {
                            return;
                        };
                        let Some((_timestamp, x, y, _z)) = value.get::<(u64, f64, f64, f64)>()
                        else {
                            return;
                        };

                        let angle = x.atan2(y).to_degrees();
                        (callback_inner.callback)(angle);
                    },
                );
                glib::ControlFlow::Continue
            });
            *self.timeout.borrow_mut() = Some(id);
        } else {
            self.inner.active.set(false);
            if let Some(id) = self.timeout.borrow_mut().take() {
                id.remove();
            }
            let session_id = self.inner.session_id.replace(-1);
            if session_id >= 0 {
                self.release_session(session_id);
            }
            self.inner.sensor.borrow_mut().take();
        }
    }
}

impl Drop for LevelSensor {
    fn drop(&mut self) {
        self.set_active(false);
    }
}
