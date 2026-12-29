//! Helper akses `serde_json::Value` untuk store passthrough.
//! Tujuan: mempertahankan paritas field (tidak menghilangkan field tak dikenal).

use serde_json::{Map, Value};

pub fn as_obj(v: &Value) -> Option<&Map<String, Value>> {
    v.as_object()
}

pub fn obj_mut<'a>(v: &'a mut Value) -> Option<&'a mut Map<String, Value>> {
    v.as_object_mut()
}

pub fn get_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(|x| x.as_str())
}

pub fn get_str_or<'a>(v: &'a Value, key: &str, default: &'a str) -> &'a str {
    get_str(v, key).unwrap_or(default)
}

pub fn get_i64(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(|x| {
        x.as_i64()
            .or_else(|| x.as_f64().map(|f| f as i64))
            .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
    })
}

pub fn get_f64(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(|x| {
        x.as_f64()
            .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
    })
}

pub fn get_bool(v: &Value, key: &str) -> Option<bool> {
    v.get(key).and_then(|x| x.as_bool())
}

pub fn get_array<'a>(v: &'a Value, key: &str) -> Option<&'a Vec<Value>> {
    v.get(key).and_then(|x| x.as_array())
}

pub fn array_mut<'a>(v: &'a mut Value, key: &str) -> Option<&'a mut Vec<Value>> {
    v.get_mut(key).and_then(|x| x.as_array_mut())
}

pub fn set_str(v: &mut Value, key: &str, val: &str) {
    if let Some(o) = v.as_object_mut() {
        o.insert(key.to_string(), Value::String(val.to_string()));
    }
}

pub fn set_i64(v: &mut Value, key: &str, val: i64) {
    if let Some(o) = v.as_object_mut() {
        o.insert(key.to_string(), Value::from(val));
    }
}

pub fn set_f64(v: &mut Value, key: &str, val: f64) {
    if let Some(o) = v.as_object_mut() {
        o.insert(key.to_string(), serde_json::Number::from_f64(val).map(Value::Number).unwrap_or(Value::Null));
    }
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Format ISO mirip JS `new Date().toISOString()` (mis. 2026-12-18T09:00:00.000Z).
pub fn epoch_ms_to_iso(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .unwrap_or_else(|| now_iso())
}

pub fn parse_iso_ms(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.timestamp_millis())
}
