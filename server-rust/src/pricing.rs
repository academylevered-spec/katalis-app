//! [MILIK AGEN R1] Parser harga Indonesia + validasi GMV — port `lib/import-validator.ts`
//! (`parseIndonesianPriceRange`, `parseIndonesianNumber`, `validatePriceFloor`,
//! `priceWarning`, `gmvPerUnitWarning` + helper-nya).
//!
//! Paritas diuji lewat `tests/pricing_parity.rs` dengan vektor yang dihasilkan
//! langsung dari fungsi TS (lihat `scripts/dump_taxonomy.mjs`).
//!
//! Catatan: pesan error (Bahasa Indonesia) disalin persis dari TS — kontrak
//! respons `ok:false,error` harus identik.

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

/// Label default pesan error (`fieldLabel ?? 'nilai'` pada TS).
pub const DEFAULT_NUMBER_LABEL: &str = "nilai";

/// Opsi `parseIndonesianNumber` — port objek `options` TS.
#[derive(Clone, Copy, Debug)]
pub struct NumberOptions<'a> {
    pub field_label: &'a str,
    pub allow_percent: bool,
    pub allow_negative: bool,
    pub integer: bool,
}

impl<'a> Default for NumberOptions<'a> {
    fn default() -> Self {
        Self {
            field_label: DEFAULT_NUMBER_LABEL,
            allow_percent: false,
            allow_negative: false,
            integer: false,
        }
    }
}

/// Set `\s` JavaScript — dipakai untuk regex yang harus identik dengan TS.
const JS_WS: &str = "\\t\\n\\u{000B}\\u{000C}\\r \\u{00A0}\\u{1680}\\u{2000}-\\u{200A}\\u{2028}\\u{2029}\\u{202F}\\u{205F}\\u{3000}\\u{FEFF}";

// Port FOREIGN_CURRENCY_RE: /(?:\$|USD|MYR|\bRM\b|SGD|EUR|€|£|GBP|¥|JPY|CNY|฿|THB|PHP|VND)/i
static FOREIGN_CURRENCY_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(?:\$|USD|MYR|\bRM\b|SGD|EUR|€|£|GBP|¥|JPY|CNY|฿|THB|PHP|VND)")
        .expect("regex statis valid")
});

// /^Rp\.?\s*/i
static RP_PREFIX_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(&format!(r"(?i)^Rp\.?[{JS_WS}]*")).expect("regex statis valid")
});

// /\s*IDR$/i
static IDR_SUFFIX_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(&format!(r"(?i)[{JS_WS}]*IDR$")).expect("regex statis valid")
});

// /^([+-]?\d+(?:[.,]\d+)?)\s*(jt|juta|m|rb|ribu|k|b|miliar|milyar)$/i
static COMPACT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(&format!(
        r"(?i)^([+-]?[0-9]+(?:[.,][0-9]+)?)[{JS_WS}]*(jt|juta|m|rb|ribu|k|b|miliar|milyar)$"
    ))
    .expect("regex statis valid")
});

// /\s*(?:-|–|—|s\.?d\.?|sampai|to)\s*/i — pemisah rentang harga
static RANGE_SPLIT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(&format!(
        r"(?i)[{JS_WS}]*(?:-|–|—|s\.?d\.?|sampai|to)[{JS_WS}]*"
    ))
    .expect("regex statis valid")
});

// /^[+-]?\d{1,3}(\.\d{3})+(,\d+)?$/ — ribuan Indonesia: 129.000 / 1.250.000,50
static ID_THOUSANDS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^[+-]?[0-9]{1,3}(?:\.[0-9]{3})+(?:,[0-9]+)?$").expect("regex statis valid")
});

// /^[+-]?\d{1,3}(,\d{3})+(\.\d+)?$/ — ribuan gaya AS: 129,000.50
static US_THOUSANDS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^[+-]?[0-9]{1,3}(?:,[0-9]{3})+(?:\.[0-9]+)?$").expect("regex statis valid")
});

// /^[+-]?\d+,\d+$/ — desimal koma Indonesia: 12,5
static DECIMAL_COMMA_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^[+-]?[0-9]+,[0-9]+$").expect("regex statis valid")
});

// /^[+-]?\d{1,3}(\.\d{3})+$/ — ribuan Indonesia tanpa desimal
static ID_THOUSANDS_ONLY_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^[+-]?[0-9]{1,3}(?:\.[0-9]{3})+$").expect("regex statis valid")
});

// /^[+-]?\d+(?:\.\d+)?$/
static FINAL_NUM_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^[+-]?[0-9]+(?:\.[0-9]+)?$").expect("regex statis valid")
});

/* ------------------------------------------------------------------ */
/* Helper angka ala JavaScript                                         */
/* ------------------------------------------------------------------ */

/// Port `Math.round()` (ties ke arah +∞): floor(x + 0.5).
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// Format angka ala JS `String(number)` untuk pesan error (bagian realistis:
/// bilangan bulat tanpa `.0`, desimal pakai titik).
fn js_number_to_string(v: f64) -> String {
    if v == 0.0 {
        return "0".to_string();
    }
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 9.0e15 {
        return format!("{}", v as i64);
    }
    format!("{v}")
}

fn opt_i64_to_value(v: Option<i64>) -> Value {
    match v {
        None => Value::Null,
        Some(x) => Value::from(x),
    }
}

/// Value JSON dari f64 hasil parser (bilangan bulat → integer JSON agar
/// perbandingan vektor sama dengan keluaran JSON.stringify TS).
pub fn js_value_f64(v: f64) -> Value {
    if v.is_finite() && v.fract() == 0.0 && v.abs() <= 9.0e15 {
        Value::from(v as i64)
    } else {
        serde_json::to_value(v).unwrap_or(Value::Null)
    }
}

fn opt_f64_to_i64(v: Option<f64>) -> Option<i64> {
    v.map(|x| js_round(x) as i64)
}

/// Set `\s` JavaScript pada `char` (untuk trim/split manual).
fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

fn js_trim(s: &str) -> String {
    s.trim_matches(is_js_whitespace).to_string()
}

/* ------------------------------------------------------------------ */
/* parseIndonesianNumber                                               */
/* ------------------------------------------------------------------ */

/// Port `parseIndonesianNumber()` untuk input `unknown` (JSON Value).
pub fn parse_indonesian_number_value(
    raw: &Value,
    options: &NumberOptions,
) -> Result<Option<f64>, String> {
    let label = options.field_label;
    match raw {
        Value::Null => Ok(None),
        Value::Bool(_) => Err(format!("{label}: nilai boolean bukan angka valid.")),
        Value::Number(n) => {
            let v = n.as_f64().unwrap_or(f64::NAN);
            if !v.is_finite() {
                return Err(format!("{label}: angka tidak terhingga / NaN."));
            }
            if !options.allow_negative && v < 0.0 {
                return Err(format!(
                    "{label}: nilai tidak boleh negatif ({}).",
                    js_number_to_string(v)
                ));
            }
            Ok(Some(if options.integer { js_round(v) } else { v }))
        }
        Value::String(s) => parse_indonesian_number(Some(s), options),
        other => parse_indonesian_number(Some(&other.to_string()), options),
    }
}

/// Port `parseIndonesianNumber()` untuk input string (`None` ≡ null/undefined).
pub fn parse_indonesian_number(
    raw: Option<&str>,
    options: &NumberOptions,
) -> Result<Option<f64>, String> {
    let label = options.field_label;
    let raw = match raw {
        None => return Ok(None),
        Some(r) => r,
    };
    let trimmed = js_trim(raw);
    if trimmed.is_empty()
        || matches!(
            trimmed.to_lowercase().as_str(),
            "-" | "—" | "n/a" | "na" | "null" | "none"
        )
    {
        return Ok(None);
    }

    if FOREIGN_CURRENCY_RE.is_match(&trimmed) {
        return Err(format!(
            "{label}: mata uang asing tidak didukung (\"{trimmed}\"); gunakan IDR / Rp."
        ));
    }

    let cleaned0 = RP_PREFIX_RE.replace(&trimmed, "").to_string();
    let cleaned1 = IDR_SUFFIX_RE.replace(&cleaned0, "").to_string();
    let mut cleaned = js_trim(&cleaned1);
    // % di-strip di kedua cabang TS (allowPercent atau tidak — hasil sama).
    if let Some(stripped) = cleaned.strip_suffix('%') {
        cleaned = js_trim(stripped);
    }

    if let Some(caps) = COMPACT_RE.captures(&cleaned) {
        let base_str = caps
            .get(1)
            .map(|m| m.as_str())
            .unwrap_or("0")
            .replace(',', ".");
        let base: f64 = base_str.parse().unwrap_or(f64::NAN);
        if !base.is_finite() {
            return Err(format!(
                "{label}: format angka ringkas tidak valid (\"{trimmed}\")."
            ));
        }
        let unit = caps
            .get(2)
            .map(|m| m.as_str())
            .unwrap_or("")
            .to_lowercase();
        let mult: f64 = match unit.as_str() {
            "k" | "rb" | "ribu" => 1_000.0,
            "m" | "jt" | "juta" => 1_000_000.0,
            "b" | "miliar" | "milyar" => 1_000_000_000.0,
            _ => 1.0,
        };
        let out = base * mult;
        if !options.allow_negative && out < 0.0 {
            return Err(format!("{label}: nilai tidak boleh negatif (\"{trimmed}\")."));
        }
        return Ok(Some(if options.integer { js_round(out) } else { out }));
    }

    // Buang whitespace di dalam angka.
    let num_str_no_ws: String = cleaned.chars().filter(|c| !is_js_whitespace(*c)).collect();
    let num_str = if ID_THOUSANDS_RE.is_match(&num_str_no_ws) {
        num_str_no_ws.replace('.', "").replace(',', ".")
    } else if US_THOUSANDS_RE.is_match(&num_str_no_ws) {
        num_str_no_ws.replace(',', "")
    } else if DECIMAL_COMMA_RE.is_match(&num_str_no_ws) {
        num_str_no_ws.replace(',', ".")
    } else if ID_THOUSANDS_ONLY_RE.is_match(&num_str_no_ws) {
        num_str_no_ws.replace('.', "")
    } else {
        num_str_no_ws
    };

    if !FINAL_NUM_RE.is_match(&num_str) {
        return Err(format!("{label}: format angka tidak valid (\"{trimmed}\")."));
    }
    let parsed: f64 = num_str.parse().unwrap_or(f64::NAN);
    if !parsed.is_finite() {
        return Err(format!("{label}: angka tidak valid (\"{trimmed}\")."));
    }
    if !options.allow_negative && parsed < 0.0 {
        return Err(format!("{label}: nilai tidak boleh negatif (\"{trimmed}\")."));
    }
    Ok(Some(if options.integer { js_round(parsed) } else { parsed }))
}

/* ------------------------------------------------------------------ */
/* parseIndonesianPriceRange                                           */
/* ------------------------------------------------------------------ */

/// Port `parseIndonesianPriceRange()` — input string (`None` ≡ null/undefined).
/// `Ok((None, None))` ≡ `{ok:true,min:null,max:null}`.
pub fn parse_indonesian_price_range(raw: Option<&str>) -> Result<(Option<i64>, Option<i64>), String> {
    let text = match raw {
        None => return Ok((None, None)),
        Some(t) => js_trim(t),
    };
    if text.is_empty() {
        return Ok((None, None));
    }
    if FOREIGN_CURRENCY_RE.is_match(&text) {
        return Err(format!(
            "Mata uang asing tidak didukung (\"{text}\"); gunakan Rupiah."
        ));
    }

    let parts: Vec<&str> = RANGE_SPLIT_RE
        .split(&text)
        .filter(|p| !js_trim(p).is_empty())
        .collect();

    if parts.len() == 2 {
        let a = parse_indonesian_number(
            Some(parts[0]),
            &NumberOptions {
                field_label: "Harga minimum",
                integer: true,
                ..Default::default()
            },
        )?;
        let b = parse_indonesian_number(
            Some(parts[1]),
            &NumberOptions {
                field_label: "Harga maksimum",
                integer: true,
                ..Default::default()
            },
        )?;
        return Ok((opt_f64_to_i64(a), opt_f64_to_i64(b)));
    }

    let single = parse_indonesian_number(
        Some(&text),
        &NumberOptions {
            field_label: "Harga",
            integer: true,
            ..Default::default()
        },
    )?;
    Ok((opt_f64_to_i64(single), opt_f64_to_i64(single)))
}

/// Port `parseIndonesianPriceRange()` untuk input `unknown` (JSON Value).
pub fn parse_indonesian_price_range_value(
    raw: &Value,
) -> Result<(Option<i64>, Option<i64>), String> {
    match raw {
        Value::Null => Ok((None, None)),
        Value::String(s) => parse_indonesian_price_range(Some(s)),
        other => parse_indonesian_price_range(Some(&other.to_string())),
    }
}

/* ------------------------------------------------------------------ */
/* Validasi & warning                                                  */
/* ------------------------------------------------------------------ */

/// Port `validatePriceFloor(price)` — pesan error bila di bawah Rp 100.
pub fn validate_price_floor(price: Option<i64>) -> Option<String> {
    let price = price?;
    if price < 100 {
        return Some(format!("Harga terlalu kecil (Rp {price}); minimum Rp 100."));
    }
    if price > 500_000_000 {
        return None;
    }
    None
}

/// Port `priceWarning(price)` — peringatan di atas Rp 500 juta.
pub fn price_warning(price: Option<i64>) -> Option<String> {
    let price = price?;
    if price > 500_000_000 {
        return Some(format!(
            "Harga di atas Rp 500 juta (Rp {price}) — periksa kembali satuan."
        ));
    }
    None
}

/// Port `gmvPerUnitWarning(estimatedGmv, sales, priceMin, priceMax)`.
pub fn gmv_per_unit_warning(
    estimated_gmv: Option<i64>,
    sales: Option<i64>,
    price_min: Option<i64>,
    price_max: Option<i64>,
) -> Option<String> {
    let gmv = estimated_gmv?;
    if gmv == 0 {
        return None;
    }
    let sales = sales?;
    if sales <= 0 {
        return None;
    }
    let min = price_min?;
    let max = price_max?;

    let per_unit = gmv as f64 / sales as f64;
    let lower = min as f64 * 0.5;
    let upper = max as f64 * 1.5;
    if per_unit < lower || per_unit > upper {
        let rounded = js_round(per_unit);
        let rounded_str = js_number_to_string(rounded);
        return Some(format!(
            "GMV per unit (Rp {rounded_str}) tidak sesuai kisaran harga produk (Rp {min} - Rp {max})."
        ));
    }
    None
}

/* ------------------------------------------------------------------ */
/* Unit test kecil (berjalan pada target bin)                          */
/* ------------------------------------------------------------------ */

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rentang_dan_satuan_ringkas() {
        assert_eq!(
            parse_indonesian_price_range(Some("Rp 22.500 - Rp 73.100")),
            Ok((Some(22_500), Some(73_100)))
        );
        assert_eq!(parse_indonesian_price_range(Some("1.5 jt")), Ok((Some(1_500_000), Some(1_500_000))));
        assert_eq!(parse_indonesian_price_range(Some("50 rb")), Ok((Some(50_000), Some(50_000))));
        assert_eq!(parse_indonesian_price_range(None), Ok((None, None)));
        assert_eq!(parse_indonesian_price_range(Some("")), Ok((None, None)));
    }

    #[test]
    fn mata_uang_asing_ditolak() {
        let err = parse_indonesian_price_range(Some("$29")).unwrap_err();
        assert_eq!(err, "Mata uang asing tidak didukung (\"$29\"); gunakan Rupiah.");
    }

    #[test]
    fn floor_dan_gmv() {
        assert!(validate_price_floor(Some(50)).is_some());
        assert_eq!(validate_price_floor(Some(100)), None);
        assert!(gmv_per_unit_warning(Some(1_000_000), Some(10), Some(10_000), Some(20_000)).is_some());
        assert_eq!(gmv_per_unit_warning(Some(150_000), Some(10), Some(10_000), Some(20_000)), None);
        assert_eq!(gmv_per_unit_warning(Some(0), Some(10), Some(10_000), Some(20_000)), None);
    }

    #[test]
    fn value_path_setara_string() {
        let opts = NumberOptions {
            integer: true,
            ..Default::default()
        };
        assert_eq!(
            parse_indonesian_number_value(&json!(49340), &opts),
            Ok(Some(49_340.0))
        );
        assert_eq!(
            parse_indonesian_number_value(&Value::Null, &opts),
            Ok(None)
        );
        assert!(parse_indonesian_number_value(&json!(true), &opts).is_err());
        assert_eq!(
            parse_indonesian_price_range_value(&json!("Rp 49.990")),
            Ok((Some(49_990), Some(49_990)))
        );
        assert_eq!(
            parse_indonesian_price_range_value(&Value::Null),
            Ok((None, None))
        );
    }
}
