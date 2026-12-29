//! [MILIK AGEN R1] Uji paritas taksonomi: semua vektor dihasilkan dari fungsi TS
//! (lib/categories.ts) via `npx tsx scripts/dump_taxonomy.mjs`.
//!
//! Crate ini menyertakan `src/types.rs` + `src/taxonomy.rs` lewat `#[path]`
//! (crate bin tidak bisa di-link dari tests/), sehingga `crate::store::…`
//! di dalam taxonomy.rs butuh stub kecil di bawah — logika seeding/migrasi asli
//! ada di store.rs dan diuji pada target bin (lihat mod tests di taxonomy.rs).

#![allow(dead_code)]

use serde_json::{json, Value};

#[path = "../src/types.rs"]
pub mod types;

#[path = "../src/taxonomy.rs"]
pub mod taxonomy;

/// Stub kompilasi untuk `crate::store::ensure_categories_seeded_and_migrated`
/// dalam konteks crate test. Tidak digunakan sebagai asersi perilaku.
pub mod store {
    use serde_json::Value;
    pub fn ensure_categories_seeded_and_migrated(_state: &mut Value) -> bool {
        false
    }
}

use taxonomy::{
    auto_categorize_from_text, build_category_tree_with_counts, build_category_tree_with_counts_value,
    build_seed_category_nodes, damerau_levenshtein, map_legacy_item_category,
    map_legacy_item_category_full, normalize_category_key, resolve_category_in_tree,
    resolve_category_in_tree_full, sanitize_category_label, slugify_category,
};
use types::CategoryNode;

const VECTORS: &str = include_str!("vectors_taxonomy.json");
const TAXONOMY: &str = include_str!("../src/taxonomy.json");

fn load_vectors() -> Value {
    serde_json::from_str(VECTORS).expect("vectors_taxonomy.json harus valid")
}

fn opt_str(v: &Value) -> Option<&str> {
    v.as_str()
}

fn seed_nodes() -> Vec<CategoryNode> {
    build_seed_category_nodes()
}

fn fail(id: &Value, what: &str, actual: &Value, expected: &Value) {
    panic!(
        "vektor {id} gagal ({what}):\n  actual   = {actual}\n  expected = {expected}"
    );
}

/* ------------------------------------------------------------------ */

#[test]
fn seed_nodes_identik_dengan_dump_ts() {
    let dumped: Value = serde_json::from_str(TAXONOMY).expect("taxonomy.json harus valid");
    let expected = dumped
        .get("seedNodes")
        .and_then(|x| x.as_array())
        .expect("seedNodes ada");

    let nodes = seed_nodes();
    let actual: Vec<Value> = nodes
        .iter()
        .map(|n| serde_json::to_value(n).expect("serialisasi CategoryNode"))
        .collect();

    assert_eq!(
        actual.len(),
        expected.len(),
        "jumlah seed node harus sama dengan dump TS"
    );
    for (a, e) in actual.iter().zip(expected.iter()) {
        if a != e {
            fail(&json!("seedNodes"), "node", a, e);
        }
    }

    let mains = nodes.iter().filter(|n| n.parent_id.is_none()).count();
    let subs = nodes.iter().filter(|n| n.parent_id.is_some()).count();
    assert_eq!(mains, 28, "seed harus tepat 28 kategori utama (test TS)");
    assert!(subs >= 60, "seed harus >= 60 subkategori (test TS)");
}

#[test]
fn slugify_sesuai_ts() {
    let v = load_vectors();
    for vec in v["slugify"].as_array().expect("slugify array") {
        let input = vec["input"].as_str().expect("input string");
        let actual = slugify_category(input);
        let expected = &vec["expected"];
        if &json!(actual) != expected {
            fail(&vec["input"], "slugify", &json!(actual), expected);
        }
    }
}

#[test]
fn sanitize_sesuai_ts() {
    let v = load_vectors();
    for vec in v["sanitize"].as_array().expect("sanitize array") {
        let input = vec["input"].as_str().expect("input string");
        let actual = sanitize_category_label(input);
        let expected = &vec["expected"];
        if &json!(actual) != expected {
            fail(&vec["input"], "sanitize", &json!(actual), expected);
        }
    }
}

#[test]
fn normalize_key_sesuai_ts() {
    let v = load_vectors();
    for vec in v["normalizeKey"].as_array().expect("normalizeKey array") {
        let input = vec["input"].as_str().expect("input string");
        let actual = normalize_category_key(input);
        let expected = &vec["expected"];
        if &json!(actual) != expected {
            fail(&vec["input"], "normalizeKey", &json!(actual), expected);
        }
    }
}

#[test]
fn damerau_levenshtein_sesuai_ts() {
    let v = load_vectors();
    for vec in v["damerau"].as_array().expect("damerau array") {
        let a = vec["a"].as_str().expect("a string");
        let b = vec["b"].as_str().expect("b string");
        let actual = damerau_levenshtein(a, b);
        let expected = vec["expected"].as_u64().expect("expected angka") as usize;
        assert_eq!(actual, expected, "damerau({a:?}, {b:?})");
    }
}

#[test]
fn resolve_category_in_tree_sesuai_ts() {
    let v = load_vectors();
    let nodes = seed_nodes();
    for vec in v["vectors"].as_array().expect("vectors array") {
        let input = &vec["input"];
        let main = opt_str(&input["category"]);
        let sub = opt_str(&input["subCategory"]);

        // Bentuk lengkap (nama kategori, visualKey, needsSubCreate, dst).
        let full = resolve_category_in_tree_full(main, sub, &nodes);
        let actual_full = serde_json::to_value(&full).expect("serialisasi resolution");
        let expected_full = &vec["expected"]["resolve"];
        if &actual_full != expected_full {
            fail(&vec["id"], "resolve full", &actual_full, expected_full);
        }

        // Wrapper bertipe yang dipakai store.rs.
        let main_str = main.unwrap_or("");
        let typed = resolve_category_in_tree(main_str, sub, &nodes);
        let exp = expected_full;
        assert_eq!(
            json!(typed.matched), exp["matched"],
            "vektor {id} typed.matched",
            id = vec["id"]
        );
        assert_eq!(
            json!(typed.category_id), exp["categoryId"],
            "vektor {id} typed.categoryId",
            id = vec["id"]
        );
        assert_eq!(
            json!(typed.subcategory_id), exp["subcategoryId"],
            "vektor {id} typed.subcategoryId",
            id = vec["id"]
        );
        assert_eq!(
            json!(typed.matched_by), exp["matchedBy"],
            "vektor {id} typed.matchedBy",
            id = vec["id"]
        );
    }
}

#[test]
fn map_legacy_item_category_sesuai_ts() {
    let v = load_vectors();
    for vec in v["vectors"].as_array().expect("vectors array") {
        let input = &vec["input"];
        let main = opt_str(&input["category"]).unwrap_or("");
        let sub = opt_str(&input["subCategory"]);
        let text = opt_str(&input["text"]);

        // Bentuk lengkap.
        let full = map_legacy_item_category_full(Some(main), sub, text);
        let actual_full = serde_json::to_value(&full).expect("serialisasi mapLegacy");
        let expected_full = &vec["expected"]["mapLegacy"];
        if &actual_full != expected_full {
            fail(&vec["id"], "mapLegacy full", &actual_full, expected_full);
        }

        // Wrapper bertipe (tanpa subcategoryId/isReview) — subset key TS.
        let typed = map_legacy_item_category(main, sub, text);
        let actual_typed = serde_json::to_value(&typed).expect("serialisasi mapLegacy typed");
        let mut expected_typed = expected_full.clone();
        if let Some(o) = expected_typed.as_object_mut() {
            o.remove("subcategoryId");
            o.remove("isReview");
        }
        if &actual_typed != &expected_typed {
            fail(&vec["id"], "mapLegacy typed", &actual_typed, &expected_typed);
        }
    }
}

#[test]
fn auto_rule_dari_teks_sesuai_ts() {
    let v = load_vectors();
    let nodes = seed_nodes();
    for vec in v["autoRuleTexts"].as_array().expect("autoRuleTexts array") {
        let text = vec["text"].as_str().expect("text string");
        let actual = auto_categorize_from_text(text, &nodes);
        let actual_json = match &actual {
            Some(g) => serde_json::to_value(g).expect("serialisasi guess"),
            None => Value::Null,
        };
        let expected = &vec["expected"];
        if &actual_json != expected {
            fail(&vec["text"], "autoRule", &actual_json, expected);
        }
    }
}

#[test]
fn build_category_tree_with_counts_sesuai_ts() {
    let v = load_vectors();
    let seed = seed_nodes();
    for vec in v["treeCounts"].as_array().expect("treeCounts array") {
        let input = &vec["input"];
        let nodes: Vec<CategoryNode> = match input["categories"].as_array() {
            Some(arr) => arr
                .iter()
                .map(|n| serde_json::from_value(n.clone()).expect("CategoryNode valid"))
                .collect(),
            None => Vec::new(), // null → seed (perilaku TS categories.length===0)
        };
        let videos = input["videos"].as_array().cloned().unwrap_or_default();
        let products = input["products"].as_array().cloned().unwrap_or_default();
        let keywords = input["keywords"].as_array().cloned().unwrap_or_default();
        let include_hidden = input["includeHidden"].as_bool().unwrap_or(false);
        let include_pending = input["includePending"].as_bool().unwrap_or(false);

        let videos_ref: Vec<Value> = videos;
        let products_ref: Vec<Value> = products;
        let keywords_ref: Vec<Value> = keywords;
        let nodes_ref: Vec<CategoryNode> = if nodes.is_empty() { seed.clone() } else { nodes };

        // 1) Bentuk JSON persis TS (main + counts {content, products, keywords, total}).
        let actual_full = build_category_tree_with_counts_value(
            &nodes_ref,
            &videos_ref,
            &products_ref,
            &keywords_ref,
            include_hidden,
            include_pending,
        );
        let actual_full = Value::Array(actual_full);
        let expected_full = &vec["expectedFull"];
        if &actual_full != expected_full {
            fail(&vec["id"], "tree full JSON", &actual_full, expected_full);
        }

        // 2) Versi bertipe (content TS dipetakan ke field videos).
        let typed = build_category_tree_with_counts(
            &nodes_ref,
            &videos_ref,
            &products_ref,
            &keywords_ref,
            include_hidden,
            include_pending,
        );
        let compact = vec["expectedCompact"].as_array().expect("expectedCompact array");
        assert_eq!(typed.len(), compact.len(), "vektor {id}: jumlah grup", id = vec["id"]);
        for (g, e) in typed.iter().zip(compact.iter()) {
            assert_eq!(g.main.id, e["mainId"].as_str().unwrap_or(""), "vektor {id} mainId", id = vec["id"]);
            let counts = &e["counts"];
            assert_eq!(g.counts.videos, counts["content"].as_i64().unwrap_or(0), "vektor {id} main content", id = vec["id"]);
            assert_eq!(g.counts.products, counts["products"].as_i64().unwrap_or(0), "vektor {id} main products", id = vec["id"]);
            assert_eq!(g.counts.keywords, counts["keywords"].as_i64().unwrap_or(0), "vektor {id} main keywords", id = vec["id"]);
            let total = counts["total"].as_i64().unwrap_or(0);
            assert_eq!(
                g.counts.videos + g.counts.products + g.counts.keywords,
                total,
                "vektor {id} main total",
                id = vec["id"]
            );
            assert_eq!(
                g.subcategories.len(),
                e["subcategories"].as_array().map(|a| a.len()).unwrap_or(0),
                "vektor {id} jumlah sub",
                id = vec["id"]
            );
            for (s, se) in g.subcategories.iter().zip(
                e["subcategories"].as_array().cloned().unwrap_or_default().iter(),
            ) {
                assert_eq!(s.node.id, se["id"].as_str().unwrap_or(""), "vektor {id} sub id", id = vec["id"]);
                let sc = &se["counts"];
                assert_eq!(s.counts.videos, sc["content"].as_i64().unwrap_or(0), "vektor {id} sub content", id = vec["id"]);
                assert_eq!(s.counts.products, sc["products"].as_i64().unwrap_or(0), "vektor {id} sub products", id = vec["id"]);
                assert_eq!(s.counts.keywords, sc["keywords"].as_i64().unwrap_or(0), "vektor {id} sub keywords", id = vec["id"]);
            }
        }
    }
}

#[test]
fn label_review_dan_meta_sesuai_ts() {
    let v = load_vectors();
    let dumped: Value = serde_json::from_str(TAXONOMY).expect("taxonomy.json valid");
    assert_eq!(
        dumped["reviewLabel"].as_str().unwrap_or(""),
        "Perlu Tinjau",
        "reviewLabel harus 'Perlu Tinjau'"
    );
    assert_eq!(
        v["meta"]["mainCount"].as_u64(),
        Some(28),
        "meta mainCount TS harus 28"
    );
}
