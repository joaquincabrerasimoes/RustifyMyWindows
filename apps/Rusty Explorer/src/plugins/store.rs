//! What Rusty Explorer keeps for each plugin, outside the plugin's folder (so updates and
//! reinstalls keep it):
//!
//! * `%APPDATA%\RustyExplorer\plugins\<id>.ini`: the values of its settings (`secret` ones
//!   DPAPI-encrypted) and the status line the plugin last reported;
//! * `%APPDATA%\RustyExplorer\plugins\<id>.secrets`: what the plugin stores with `secret.set`
//!   (tokens...), DPAPI-encrypted, readable only by this Windows user;
//! * `%LOCALAPPDATA%\RustyExplorer\plugin-data\<id>\`: a folder the plugin may use freely.
use super::manifest::{Manifest, SettingType};
use crate::json::Json;
use std::collections::BTreeMap;

pub fn settings_dir() -> String {
    format!(r"{}\plugins", crate::config::config_dir())
}

pub fn data_path(id: &str) -> String {
    format!(r"{}\RustyExplorer\plugin-data\{}", std::env::var("LOCALAPPDATA").unwrap_or_default(), id)
}
pub fn data_dir(id: &str) -> String {
    let d = data_path(id);
    let _ = std::fs::create_dir_all(&d);
    d
}

/// A file is read, changed and written again: one at a time.
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn read_kv(path: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    if let Ok(t) = std::fs::read_to_string(path) {
        for line in t.lines() {
            if let Some((k, v)) = line.split_once('=') {
                m.insert(k.trim().to_string(), v.to_string());
            }
        }
    }
    m
}

fn write_kv(path: &str, m: &BTreeMap<String, String>) {
    let _ = std::fs::create_dir_all(settings_dir());
    let mut s = String::new();
    for (k, v) in m {
        s.push_str(k);
        s.push('=');
        s.push_str(&v.replace(['\r', '\n'], " "));
        s.push('\n');
    }
    let tmp = format!("{path}.tmp");
    if std::fs::write(&tmp, s).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn ini_path(id: &str) -> String {
    format!(r"{}\{}.ini", settings_dir(), id)
}
fn secrets_path(id: &str) -> String {
    format!(r"{}\{}.secrets", settings_dir(), id)
}

/// Every setting of the manifest with its value (or default), secrets decrypted: what the plugin
/// gets in `initialize` and `settings.changed`.
pub fn settings(m: &Manifest) -> Json {
    let stored = read_kv(&ini_path(&m.id));
    let mut out = Json::Obj(vec![]);
    for s in &m.settings {
        if s.ty == SettingType::Button {
            continue;
        }
        let raw = stored.get(&format!("set.{0}", s.key)).cloned();
        let v = match (&s.ty, raw) {
            (SettingType::Secret, Some(r)) => crate::config::unprotect(&r).unwrap_or_default(),
            (_, Some(r)) => r,
            (_, None) => s.default.clone(),
        };
        let j = match s.ty {
            SettingType::Toggle => Json::Bool(matches!(v.as_str(), "1" | "true" | "yes" | "on")),
            _ => Json::Str(v),
        };
        out.set(&s.key, j);
    }
    out
}

/// A setting as it is stored (not for secrets), "" when the user never set it.
pub fn value(id: &str, key: &str) -> String {
    read_kv(&ini_path(id)).remove(&format!("set.{0}", key)).unwrap_or_default()
}
/// Is there anything of a plugin with this id?
pub fn exists(id: &str) -> bool {
    [data_path(id), ini_path(id), secrets_path(id)].iter().any(|p| crate::util::path_exists(p))
}

/// One setting's value as text ("" when unset).
pub fn setting(m: &Manifest, key: &str) -> String {
    match settings(m).get(key) {
        Some(Json::Bool(b)) => if *b { "1" } else { "0" }.to_string(),
        Some(Json::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

pub fn set_setting(m: &Manifest, key: &str, value: &str) {
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let path = ini_path(&m.id);
    let mut kv = read_kv(&path);
    let secret = m.settings.iter().any(|s| s.key == key && s.ty == SettingType::Secret);
    kv.insert(format!("set.{0}", key), if secret { crate::config::protect(value) } else { value.to_string() });
    write_kv(&path, &kv);
}

/// The status line the plugin reported last ("Signed in as ...").
pub fn status(id: &str) -> String {
    read_kv(&ini_path(id)).get("status").cloned().unwrap_or_default()
}
pub fn set_status(id: &str, text: &str) {
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let path = ini_path(id);
    let mut kv = read_kv(&path);
    if kv.get("status").map(|s| s.as_str()) == Some(text) {
        return;
    }
    kv.insert("status".into(), text.to_string());
    write_kv(&path, &kv);
}

pub fn secret(id: &str, key: &str) -> Option<String> {
    read_kv(&secrets_path(id)).get(key).and_then(|v| crate::config::unprotect(v))
}
/// Is there one, without reading it?
pub fn has_secret(id: &str, key: &str) -> bool {
    read_kv(&secrets_path(id)).contains_key(key)
}
pub fn set_secret(id: &str, key: &str, value: Option<&str>) {
    let path = secrets_path(id);
    let mut kv = read_kv(&path);
    match value {
        Some(v) => {
            kv.insert(key.to_string(), crate::config::protect(v));
        }
        None => {
            kv.remove(key);
        }
    }
    write_kv(&path, &kv);
}

/// Forget everything about a plugin (it was removed).
pub fn forget(id: &str) {
    let _ = std::fs::remove_file(ini_path(id));
    let _ = std::fs::remove_file(secrets_path(id));
}
