//! [MILIK AGEN R1] Uji paritas parser harga Indonesia: vektor dihasilkan langsung
//! dari fungsi TS (lib/import-validator.ts) via `npx tsx scripts/dump_taxonomy.mjs`.

#![allow(dead_code)]

use serde_json::{json, Value};

#[path = "../src/pricing.rs"]
pub mod pricing;

use pricing::{
    gmv_per_unit_warning, js_value_f64, parse_indonesian_number_value, parse_indonesian_price_range_value,
    price_warning, validate_price_floor, NumberOptions,
};

const VECTORS: &str = include_str!("vectors_pricing.json");

fn load_vectors() -> Value {
    serde_json::from_str(VECTORS).expect("vectors_pricing.json harus valid")
}

fn fail(what: &str, input: &Value, actual: &Value, expected: &Value) {
    panic!("vektor {what} gagal:\n  input    = {input}\n  actual   = {actual}\n  expected = {expected}");
}

fn range_result_value(res: Result<(Option<i64>, Option<i64>), String>) -> Value {
    match res {
        Ok((min, max)) => json!({
            "ok": true,
            "min": min.map(|v| json!(v)).unwrap_or(Value::Null),
            "max": max.map(|v| json!(v)).unwrap_or(Value::Null),
        }),
        Err(err) => json!({ "ok": false, "error": err }),
    }
}

fn number_result_value(res: Result<Option<f64>, String>) -> Value {
    match res {
        Ok(value) => json!({
            "ok": true,
            "value": value.map(js_value_f64).unwrap_or(Value::Null),
        }),
        Err(err) => json!({ "ok": false, "error": err }),
    }
}

fn optional_string_value(res: Option<String>) -> Value {
    match res {
        Some(s) => json!(s),
        None => Value::Null,
    }
}

#[test]
fn parse_indonesian_price_range_sesuai_ts() {
    let v = load_vectors();
    for vec in v["parseRange"].as_array().expect("parseRange array") {
        let raw = &vec["input"]["raw"];
        let actual = range_result_value(parse_indonesian_price_range_value(raw));
        let expected = &vec["expected"];
        if &actual != expected {
            fail("parseRange", raw, &actual, expected);
        }
    }
}

#[test]
fn parse_indonesian_number_sesuai_ts() {
    let v = load_vectors();
    for vec in v["parseNumber"].as_array().expect("parseNumber array") {
        let raw = &vec["input"]["raw"];
        let opts_in = &vec["input"]["options"];
        let opts = NumberOptions {
            field_label: opts_in
                .get("fieldLabel")
                .and_then(|x| x.as_str())
                .unwrap_or("nilai"),
            allow_percent: opts_in.get("allowPercent").and_then(|x| x.as_bool()).unwrap_or(false),
            allow_negative: opts_in.get("allowNegative").and_then(|x| x.as_bool()).unwrap_or(false),
            integer: opts_in.get("integer").and_then(|x| x.as_bool()).unwrap_or(false),
        };
        let actual = number_result_value(parse_indonesian_number_value(raw, &opts));
        let expected = &vec["expected"];
        if &actual != expected {
            fail("parseNumber", &vec["input"], &actual, expected);
        }
    }
}

#[test]
fn validate_price_floor_sesuai_ts() {
    let v = load_vectors();
    for vec in v["priceFloor"].as_array().expect("priceFloor array") {
        let price = vec["input"]["price"].as_i64();
        let actual = optional_string_value(validate_price_floor(price));
        let expected = &vec["expected"];
        if &actual != expected {
            fail("priceFloor", &vec["input"], &actual, expected);
        }
    }
}

#[test]
fn price_warning_sesuai_ts() {
    let v = load_vectors();
    for vec in v["priceWarning"].as_array().expect("priceWarning array") {
        let price = vec["input"]["price"].as_i64();
        let actual = optional_string_value(price_warning(price));
        let expected = &vec["expected"];
        if &actual != expected {
            fail("priceWarning", &vec["input"], &actual, expected);
        }
    }
}

#[test]
fn gmv_per_unit_warning_sesuai_ts() {
    let v = load_vectors();
    for vec in v["gmvPerUnit"].as_array().expect("gmvPerUnit array") {
        let input = &vec["input"];
        let actual = optional_string_value(gmv_per_unit_warning(
            input["estimatedGmv"].as_i64(),
            input["sales"].as_i64(),
            input["priceMin"].as_i64(),
            input["priceMax"].as_i64(),
        ));
        let expected = &vec["expected"];
        if &actual != expected {
            fail("gmvPerUnit", input, &actual, expected);
        }
    }
}

#[test]
fn jumlah_vektor_memenuhi_kuota() {
    let v = load_vectors();
    let range = v["parseRange"].as_array().map(|a| a.len()).unwrap_or(0);
    let number = v["parseNumber"].as_array().map(|a| a.len()).unwrap_or(0);
    let floor = v["priceFloor"].as_array().map(|a| a.len()).unwrap_or(0);
    let warn = v["priceWarning"].as_array().map(|a| a.len()).unwrap_or(0);
    let gmv = v["gmvPerUnit"].as_array().map(|a| a.len()).unwrap_or(0);
    assert!(range >= 40, "vektor parseRange minimal 40, dapat {range}");
    assert!(floor + warn + gmv >= 40, "vektor floor/warning/gmv minimal 40");
    assert!(number >= 20, "vektor parseNumber minimal 20");
}
