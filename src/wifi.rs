// SPDX-License-Identifier: GPL-2.0-or-later
//
// Copyright 2026 nico359

//! Wi-Fi QR parsing and NetworkManager connection setup.
//!
//! Connection setup makes blocking system-bus calls and is intended to be run
//! from a worker thread.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gtk::gio;
use gtk::glib;
use gtk::glib::variant::{ObjectPath, ToVariant};

const NM_NAME: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const NM_IFACE: &str = "org.freedesktop.NetworkManager";
const NM_SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const NM_SETTINGS_IFACE: &str = "org.freedesktop.NetworkManager.Settings";
const NM_CONNECTION_IFACE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const NM_DEVICE_IFACE: &str = "org.freedesktop.NetworkManager.Device";
const NM_ACTIVE_IFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const PROPERTIES_IFACE: &str = "org.freedesktop.DBus.Properties";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WifiSecurity {
    Open,
    WpaPsk,
    Sae,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiQr {
    pub ssid: String,
    pub password: Option<String>,
    pub security: WifiSecurity,
    pub hidden: bool,
}

/// Parse a `WIFI:` QR payload. Returns `None` when the payload is not a Wi-Fi
/// QR code at all, and `Some(Err(..))` when it is one we cannot represent.
pub fn parse_wifi_qr(text: &str) -> Option<Result<WifiQr, String>> {
    let text = text.trim();
    if !text
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("WIFI:"))
    {
        return None;
    }
    let fields = match parse_fields(&text[5..]) {
        Some(fields) => fields,
        None => return Some(Err("Invalid Wi-Fi QR code".to_string())),
    };

    let mut ssid = None;
    let mut password = None;
    let mut hidden = false;
    let mut security_name = String::from("nopass");
    for (key, value) in fields {
        match key.as_str() {
            "S" => ssid = Some(value),
            "P" => password = Some(value),
            "H" => hidden = value.eq_ignore_ascii_case("true"),
            "T" => security_name = value,
            _ => {}
        }
    }

    let Some(ssid) = ssid.filter(|ssid| !ssid.is_empty()) else {
        return Some(Err("Wi-Fi QR code has no network name".to_string()));
    };
    let security = match security_name.as_str() {
        "" | "nopass" => WifiSecurity::Open,
        value if value.eq_ignore_ascii_case("WPA")
            || value.eq_ignore_ascii_case("WPA2")
            || value.eq_ignore_ascii_case("WPA3") =>
        {
            WifiSecurity::WpaPsk
        }
        value if value.eq_ignore_ascii_case("SAE") => WifiSecurity::Sae,
        value if value.eq_ignore_ascii_case("WEP") => {
            return Some(Err("WEP Wi-Fi networks are not supported".to_string()));
        }
        other => {
            return Some(Err(format!("Unsupported Wi-Fi security: {other}")));
        }
    };
    if security != WifiSecurity::Open && password.as_deref().unwrap_or("").is_empty() {
        return Some(Err("Wi-Fi QR code has no password".to_string()));
    }

    Some(Ok(WifiQr {
        ssid,
        password,
        security,
        hidden,
    }))
}

fn parse_fields(input: &str) -> Option<Vec<(String, String)>> {
    let mut chars = input.chars();
    let mut fields = Vec::new();
    while let Some(first) = chars.next() {
        if first == ';' {
            continue;
        }
        let mut key = String::new();
        key.push(first);
        let mut key_ended = false;
        while let Some(c) = chars.next() {
            match c {
                '\\' => key.push(chars.next()?),
                ':' => {
                    key_ended = true;
                    break;
                }
                ';' => return None,
                _ => key.push(c),
            }
        }
        if !key_ended {
            return None;
        }

        let mut value = String::new();
        let mut value_ended = false;
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    let escaped = chars.next()?;
                    value.push(if escaped == 'n' { '\n' } else { escaped });
                }
                ';' => {
                    value_ended = true;
                    break;
                }
                _ => value.push(c),
            }
        }
        if !value_ended {
            return None;
        }
        fields.push((key, value));
    }
    Some(fields)
}

fn vmap(entries: Vec<(&str, glib::Variant)>) -> HashMap<String, glib::Variant> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

fn build_settings(config: &WifiQr) -> HashMap<String, HashMap<String, glib::Variant>> {
    let mut wireless = vmap(vec![
        ("ssid", config.ssid.as_bytes().to_variant()),
        ("mode", "infrastructure".to_variant()),
        ("hidden", config.hidden.to_variant()),
    ]);
    let mut settings = HashMap::new();
    settings.insert(
        "connection".to_string(),
        vmap(vec![
            ("id", config.ssid.clone().to_variant()),
            (
                "uuid",
                glib::uuid_string_random().as_str().to_variant(),
            ),
            ("type", "802-11-wireless".to_variant()),
            ("autoconnect", true.to_variant()),
        ]),
    );

    if config.security != WifiSecurity::Open {
        wireless.insert(
            "security".to_string(),
            "802-11-wireless-security".to_variant(),
        );
        let key_mgmt = match config.security {
            WifiSecurity::WpaPsk => "wpa-psk",
            WifiSecurity::Sae => "sae",
            WifiSecurity::Open => unreachable!(),
        };
        let mut security = vmap(vec![("key-mgmt", key_mgmt.to_variant())]);
        if config.security == WifiSecurity::WpaPsk {
            security.insert("auth-alg".to_string(), "open".to_variant());
        }
        if let Some(password) = &config.password {
            security.insert("psk".to_string(), password.clone().to_variant());
        }
        settings.insert("802-11-wireless-security".to_string(), security);
    }
    settings.insert("802-11-wireless".to_string(), wireless);
    settings.insert(
        "ipv4".to_string(),
        vmap(vec![("method", "auto".to_variant())]),
    );
    settings.insert(
        "ipv6".to_string(),
        vmap(vec![("method", "auto".to_variant())]),
    );
    settings
}

fn call(
    connection: &gio::DBusConnection,
    path: &str,
    interface: &str,
    method: &str,
    parameters: Option<&glib::Variant>,
    timeout_ms: i32,
) -> Result<glib::Variant, String> {
    connection
        .call_sync(
            Some(NM_NAME),
            path,
            interface,
            method,
            parameters,
            None,
            gio::DBusCallFlags::NONE,
            timeout_ms,
            None::<&gio::Cancellable>,
        )
        .map_err(|error| error.message().to_string())
}

fn get_property(
    connection: &gio::DBusConnection,
    path: &str,
    interface: &str,
    property: &str,
) -> Result<glib::Variant, String> {
    let params = (interface, property).to_variant();
    let reply = call(
        connection,
        path,
        PROPERTIES_IFACE,
        "Get",
        Some(&params),
        5000,
    )?;
    reply
        .get::<(glib::Variant,)>()
        .map(|(value,)| value)
        .ok_or_else(|| format!("unexpected NetworkManager reply for {property}"))
}

fn set_wireless_enabled(connection: &gio::DBusConnection) -> Result<(), String> {
    let enabled = get_property(connection, NM_PATH, NM_IFACE, "WirelessEnabled")?
        .get::<bool>()
        .unwrap_or(true);
    if enabled {
        return Ok(());
    }
    let value = glib::Variant::from_variant(&true.to_variant());
    let params = (NM_IFACE, "WirelessEnabled", value).to_variant();
    call(
        connection,
        NM_PATH,
        PROPERTIES_IFACE,
        "Set",
        Some(&params),
        10000,
    )?;
    Ok(())
}

fn find_wifi_device(connection: &gio::DBusConnection) -> Result<String, String> {
    let reply = call(connection, NM_PATH, NM_IFACE, "GetDevices", None, 5000)?;
    let (devices,) = reply
        .get::<(Vec<ObjectPath>,)>()
        .ok_or_else(|| "unexpected NetworkManager device list".to_string())?;
    for device in devices {
        let path = device.as_str();
        let kind = get_property(connection, path, NM_DEVICE_IFACE, "DeviceType")
            .ok()
            .and_then(|value| value.get::<u32>());
        if kind != Some(2) {
            continue;
        }
        let managed = get_property(connection, path, NM_DEVICE_IFACE, "Managed")
            .ok()
            .and_then(|value| value.get::<bool>())
            .unwrap_or(false);
        if !managed {
            continue;
        }
        let interface = get_property(connection, path, NM_DEVICE_IFACE, "Interface")
            .ok()
            .and_then(|value| value.str().map(str::to_string))
            .unwrap_or_default();
        if interface.starts_with("ap") || interface.starts_with("p2p") {
            continue;
        }
        return Ok(path.to_string());
    }
    Err("No managed Wi-Fi interface found".to_string())
}

fn remove_saved_connections(connection: &gio::DBusConnection, ssid: &str) -> Result<(), String> {
    let reply = call(
        connection,
        NM_SETTINGS_PATH,
        NM_SETTINGS_IFACE,
        "ListConnections",
        None,
        5000,
    )?;
    let (connections,) = reply
        .get::<(Vec<ObjectPath>,)>()
        .ok_or_else(|| "unexpected NetworkManager connection list".to_string())?;
    for path in connections {
        let Ok(reply) = call(
            connection,
            path.as_str(),
            NM_CONNECTION_IFACE,
            "GetSettings",
            None,
            5000,
        ) else {
            continue;
        };
        let Some((settings,)) = reply
            .get::<(HashMap<String, HashMap<String, glib::Variant>>,)>()
        else {
            continue;
        };
        let is_wifi = settings
            .get("connection")
            .and_then(|section| section.get("type"))
            .and_then(|value| value.str())
            == Some("802-11-wireless");
        if !is_wifi {
            continue;
        }
        let same_ssid = settings
            .get("802-11-wireless")
            .and_then(|section| section.get("ssid"))
            .and_then(|value| value.get::<Vec<u8>>())
            .is_some_and(|bytes| bytes == ssid.as_bytes());
        if same_ssid {
            let _ = call(
                connection,
                path.as_str(),
                NM_CONNECTION_IFACE,
                "Delete",
                None,
                5000,
            );
        }
    }
    Ok(())
}

/// Connect to the Wi-Fi network described by a scanned QR code.
pub fn connect(config: &WifiQr) -> Result<(), String> {
    let connection = gio::bus_get_sync(gio::BusType::System, None::<&gio::Cancellable>)
        .map_err(|error| error.message().to_string())?;
    set_wireless_enabled(&connection)?;
    let device = find_wifi_device(&connection)?;
    remove_saved_connections(&connection, &config.ssid)?;

    let settings = build_settings(config);
    let device = ObjectPath::try_from(device).map_err(|error| error.to_string())?;
    let root = ObjectPath::try_from("/").map_err(|error| error.to_string())?;
    let options = HashMap::<String, glib::Variant>::new();
    let params = (settings, device, root, options).to_variant();
    let reply = call(
        &connection,
        NM_PATH,
        NM_IFACE,
        "AddAndActivateConnection2",
        Some(&params),
        30000,
    )?;
    let (_, active, _) = reply
        .get::<(ObjectPath, ObjectPath, HashMap<String, glib::Variant>)>()
        .ok_or_else(|| "unexpected NetworkManager activation reply".to_string())?;

    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        let state = get_property(&connection, active.as_str(), NM_ACTIVE_IFACE, "State")
            .ok()
            .and_then(|value| value.get::<u32>());
        match state {
            Some(2) => return Ok(()),
            Some(4) => {
                return Err("NetworkManager could not activate the connection".to_string());
            }
            _ => {}
        }
        if Instant::now() >= deadline {
            return Err("Timed out waiting for the Wi-Fi connection".to_string());
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wpa_wifi_qr_with_escapes() {
        let parsed = parse_wifi_qr(
            r"WIFI:T:WPA;S:Cafe\;Guest;P:p\:a\;s\;s;H:true;;",
        )
        .unwrap()
        .unwrap();
        assert_eq!(parsed.ssid, "Cafe;Guest");
        assert_eq!(parsed.password.as_deref(), Some("p:a;s;s"));
        assert_eq!(parsed.security, WifiSecurity::WpaPsk);
        assert!(parsed.hidden);
    }

    #[test]
    fn parses_open_wifi_qr() {
        let parsed = parse_wifi_qr("WIFI:T:nopass;S:OpenNet;;")
            .unwrap()
            .unwrap();
        assert_eq!(parsed.ssid, "OpenNet");
        assert_eq!(parsed.security, WifiSecurity::Open);
        assert_eq!(parsed.password, None);
    }

    #[test]
    fn rejects_non_wifi_payload() {
        assert!(parse_wifi_qr("https://example.com").is_none());
    }

    #[test]
    fn builds_networkmanager_settings_variant() {
        let config = WifiQr {
            ssid: "TestNet".to_string(),
            password: Some("secret123".to_string()),
            security: WifiSecurity::WpaPsk,
            hidden: false,
        };
        let settings = build_settings(&config);
        assert_eq!(settings.to_variant().type_().as_str(), "a{sa{sv}}");
        let device = ObjectPath::try_from("/org/freedesktop/NetworkManager/Devices/11").unwrap();
        let root = ObjectPath::try_from("/").unwrap();
        let options = HashMap::<String, glib::Variant>::new();
        let params = (settings, device, root, options).to_variant();
        assert_eq!(params.type_().as_str(), "(a{sa{sv}}ooa{sv})");
    }
}
