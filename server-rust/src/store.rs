//! Store inti: load/save atomik dengan mtime-reload dua arah (dipakai bersama
//! proses Next.js), seeding kategori, snapshot workspace, overview admin,
//! kuota request WIB, dan validasi sesi. Port dari lib/server-store.ts.

use serde_json::{json, Map, Value};

use crate::error::ApiError;
use crate::state::AppState;
use crate::types::CategoryNode;
use crate::{auth, jsonutil, taxonomy};

fn parse_iso_or_now(s: Option<&str>) -> i64 {
    s.and_then(jsonutil::parse_iso_ms).unwrap_or_else(|| chrono::Utc::now().timestamp_millis())
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Ambil state store terkini (reload bila mtime berubah). Selalu clone.
pub fn load_store(app: &AppState) -> Result<Value, ApiError> {
    let mut cache = app
        .store_cache
        .write()
        .map_err(|_| ApiError::internal("Store terkunci."))?;
    let path = &app.config.store_path;
    let meta = std::fs::metadata(path).ok();
    let mtime = meta.as_ref().and_then(|m| m.modified().ok());

    if let Some(current) = cache.value.as_ref() {
        if meta.is_none() {
            return Ok(current.clone());
        }
        if cache.mtime.is_some() && cache.mtime == mtime {
            return Ok(current.clone());
        }
    }

    if let Some(raw) = std::fs::read_to_string(path).ok() {
        if let Ok(mut parsed) = serde_json::from_str::<Value>(&raw) {
            apply_default_shape(&mut parsed);
            if taxonomy::ensure_categories_seeded_and_migrated(&mut parsed) {
                write_store_atomic(app, &parsed).ok(); // perbaikan seed: gagal tulis tidak fatal
                refresh_cache(&mut cache, app, &parsed);
            } else {
                refresh_cache_mtime(&mut cache, mtime, &parsed);
            }
            return Ok(parsed);
        }
    }

    // Store baru selalu mulai kosong: admin mengisi data riil lewat impor.
    let mut fresh = build_seed_state();
    taxonomy::ensure_categories_seeded_and_migrated(&mut fresh);
    write_store_atomic(app, &fresh)?;
    refresh_cache(&mut cache, app, &fresh);
    Ok(fresh)
}

fn refresh_cache(cache: &mut crate::state::StoreCache, app: &AppState, v: &Value) {
    cache.value = Some(v.clone());
    cache.mtime = std::fs::metadata(&app.config.store_path)
        .ok()
        .and_then(|m| m.modified().ok());
}

fn refresh_cache_mtime(
    cache: &mut crate::state::StoreCache,
    mtime: Option<std::time::SystemTime>,
    v: &Value,
) {
    cache.value = Some(v.clone());
    cache.mtime = mtime;
}

/// Simpan state apa adanya (tanpa bump syncVersion) — untuk alur khusus.
pub fn save_store_raw(app: &AppState, v: &Value) -> Result<(), ApiError> {
    let _w = app
        .store_write
        .lock()
        .map_err(|_| ApiError::internal("Store terkunci."))?;
    write_store_atomic(app, v)?;
    let mut cache = app
        .store_cache
        .write()
        .map_err(|_| ApiError::internal("Store terkunci."))?;
    refresh_cache(&mut cache, app, v);
    Ok(())
}

/// Mutasi + bump syncVersion + emit event (port saveAndEmit()).
pub fn mutate_store<T>(
    app: &AppState,
    event: Value,
    f: impl FnOnce(&mut Value) -> T,
) -> Result<T, ApiError> {
    let _w = app
        .store_write
        .lock()
        .map_err(|_| ApiError::internal("Store terkunci."))?;
    let mut v = load_store_locked(app)?;
    let result = f(&mut v);

    // bump syncVersion
    let current = v.get("syncVersion").and_then(|x| x.as_i64()).unwrap_or(1);
    if let Some(o) = v.as_object_mut() {
        o.insert("syncVersion".into(), Value::from(current + 1));
        o.insert("updatedAt".into(), Value::String(jsonutil::now_iso()));
    }
    prune_idempotency(&mut v);
    // Tulis ke disk dulu: jika gagal (ENOSPC/EACCES), error dinaikkan SEBELUM
    // event SSE dikirim dan cache diperbarui, agar memori/klien tidak menyangka
    // tulisan berhasil padahal data hilang.
    write_store_atomic(app, &v)?;

    let sync_version = current + 1;
    let mut payload = event;
    if let Some(o) = payload.as_object_mut() {
        o.insert("syncVersion".into(), Value::from(sync_version));
        o.insert("timestamp".into(), Value::String(jsonutil::now_iso()));
    }
    let _ = app.bus.send(payload);

    let mut cache = app
        .store_cache
        .write()
        .map_err(|_| ApiError::internal("Store terkunci."))?;
    refresh_cache(&mut cache, app, &v);
    Ok(result)
}

fn load_store_locked(app: &AppState) -> Result<Value, ApiError> {
    let mut cache = app
        .store_cache
        .write()
        .map_err(|_| ApiError::internal("Store terkunci."))?;
    let path = &app.config.store_path;
    let meta = std::fs::metadata(path).ok();
    let mtime = meta.as_ref().and_then(|m| m.modified().ok());
    if let Some(current) = cache.value.as_ref() {
        if meta.is_none() || (cache.mtime.is_some() && cache.mtime == mtime) {
            return Ok(current.clone());
        }
    }
    drop(cache);
    load_store(app)
}

fn write_store_atomic(app: &AppState, v: &Value) -> Result<(), ApiError> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let path = &app.config.store_path;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| ApiError::internal(&format!("Gagal menyiapkan direktori store: {e}")))?;
    }
    let tmp = format!(
        "{}.tmp.{}.{}",
        path.to_string_lossy(),
        std::process::id(),
        chrono::Utc::now().timestamp_millis()
    );
    let pretty = serde_json::to_string_pretty(v)
        .map_err(|e| ApiError::internal(&format!("Gagal serialisasi store: {e}")))?;
    // 0600: store memuat hash kredensial, secret key hash, dan data pengguna.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| ApiError::internal(&format!("Gagal menulis store sementara: {e}")))?;
    file.write_all(pretty.as_bytes())
        .map_err(|e| ApiError::internal(&format!("Gagal menulis store sementara: {e}")))?;
    let _ = file.sync_all();
    drop(file);
    std::fs::rename(&tmp, path)
        .map_err(|e| ApiError::internal(&format!("Gagal mengganti store secara atomik: {e}")))?;
    Ok(())
}

/// Port struktur default PersistedStoreState — field hilang diisi default.
fn apply_default_shape(v: &mut Value) {
    let defaults: Value = json!({
        "adminCredentialHash": Value::Null,
        "adminTokenVersion": 1,
        "users": [],
        "videos": [],
        "products": [],
        "keywords": [],
        "productViewRecords": {},
        "syncLogs": [],
        "mappingProfiles": {},
        "importHistory": [],
        "idempotencyRecords": {},
        "productRequests": [],
        "settings": { "dailyProductRequestLimit": 10 },
        "syncVersion": 1,
    });
    let Some(obj) = v.as_object_mut() else { return };
    if !obj.contains_key("adminCredentialHash") {
        obj.insert("adminCredentialHash".into(), Value::Null);
    }
    if !obj.contains_key("adminTokenVersion") {
        obj.insert("adminTokenVersion".into(), Value::from(1));
    }
    if !obj.contains_key("categories") {
        let seeds = taxonomy::build_seed_category_nodes();
        obj.insert("categories".into(), serde_json::to_value(seeds).unwrap_or_else(|_| json!([])));
    }
    for key in ["users", "videos", "products", "keywords", "syncLogs", "importHistory", "productRequests"] {
        if !obj.get(key).map(|x| x.is_array()).unwrap_or(false) {
            obj.insert(key.into(), defaults[key].clone());
        }
    }
    for key in ["productViewRecords", "mappingProfiles", "idempotencyRecords"] {
        if !obj.get(key).map(|x| x.is_object()).unwrap_or(false) {
            obj.insert(key.into(), defaults[key].clone());
        }
    }
    let limit_ok = obj
        .get("settings")
        .and_then(|s| s.get("dailyProductRequestLimit"))
        .and_then(|x| x.as_f64())
        .map(|f| f > 0.0)
        .unwrap_or(false);
    if !limit_ok {
        obj.insert("settings".into(), defaults["settings"].clone());
    }
    if !obj.get("syncVersion").map(|x| x.is_i64() || x.is_u64()).unwrap_or(false) {
        obj.insert("syncVersion".into(), Value::from(1));
    }
    if !obj.get("updatedAt").map(|x| x.is_string()).unwrap_or(false) {
        obj.insert("updatedAt".into(), Value::String(jsonutil::now_iso()));
    }
}

pub fn build_seed_state() -> Value {
    let seeds = taxonomy::build_seed_category_nodes();
    json!({
        "adminCredentialHash": Value::Null,
        "adminTokenVersion": 1,
        "categories": seeds,
        "users": [],
        "videos": [],
        "products": [],
        "keywords": [],
        "productViewRecords": {},
        "syncLogs": [],
        "mappingProfiles": {},
        "importHistory": [],
        "idempotencyRecords": {},
        "productRequests": [],
        "settings": { "dailyProductRequestLimit": 10 },
        "syncVersion": 1,
        "updatedAt": jsonutil::now_iso(),
    })
}

/// Port ensureCategoriesSeededAndMigrated() — seeding idempoten + migrasi legacy.
pub fn ensure_categories_seeded_and_migrated(state: &mut Value) -> bool {
    let mut changed = false;
    if !state.get("categories").map(|c| c.is_array()).unwrap_or(false) {
        if let Some(o) = state.as_object_mut() {
            o.insert("categories".into(), json!([]));
        }
        changed = true;
    }

    let seed_nodes = taxonomy::build_seed_category_nodes();
    let categories = state.get("categories").and_then(|c| c.as_array()).cloned().unwrap_or_default();
    let mut existing_ids: Vec<String> = categories
        .iter()
        .filter_map(|c| c.get("id").and_then(|x| x.as_str()).map(String::from))
        .collect();
    let mut existing_slugs: Vec<String> = categories
        .iter()
        .filter_map(|c| {
            let slug = c.get("slug")?.as_str()?;
            let parent = c.get("parentId").and_then(|x| x.as_str()).unwrap_or("root");
            Some(format!("{}::{}", parent, slug))
        })
        .collect();

    for seed in &seed_nodes {
        let slug_key = format!(
            "{}::{}",
            seed.parent_id.as_deref().unwrap_or("root"),
            seed.slug
        );
        if !existing_ids.contains(&seed.id) && !existing_slugs.contains(&slug_key) {
            if let Some(arr) = state.get_mut("categories").and_then(|c| c.as_array_mut()) {
                arr.push(serde_json::to_value(seed).unwrap_or(Value::Null));
            }
            existing_ids.push(seed.id.clone());
            existing_slugs.push(slug_key);
            changed = true;
        }
    }

    // Migrasi legacy pada videos, products, keywords, productViewRecords
    let migrate_items = |state: &mut Value, key: &str, text_field: &str, has_category: bool| -> bool {
        let mut local_changed = false;
        let nodes = nodes_from_state(state);
        if let Some(items) = state.get_mut(key).and_then(|x| x.as_array_mut()) {
            for item in items.iter_mut() {
                if has_category && !item.get("category").map(|c| c.is_string()).unwrap_or(false) {
                    continue;
                }
                let category = item.get("category").and_then(|c| c.as_str()).unwrap_or("").to_string();
                let sub = item
                    .get("subCategory")
                    .or_else(|| item.get("subcategory"))
                    .and_then(|c| c.as_str())
                    .map(String::from);
                let text = item
                    .get(text_field)
                    .and_then(|c| c.as_str())
                    .map(String::from);
                let mapped = taxonomy::map_legacy_item_category(&category, sub.as_deref(), text.as_deref());
                if mapped.migrated {
                    jsonutil::set_str(item, "category", &mapped.category);
                    if let Some(sc) = mapped.sub_category {
                        if item.get("subCategory").and_then(|x| x.as_str()).unwrap_or("").is_empty() {
                            jsonutil::set_str(item, "subCategory", &sc);
                        }
                    }
                    if let Some(cid) = mapped.category_id {
                        if item.get("categoryId").and_then(|x| x.as_str()).unwrap_or("").is_empty() {
                            jsonutil::set_str(item, "categoryId", &cid);
                        }
                    }
                    local_changed = true;
                } else if item.get("categoryId").map(|x| x.is_string()).unwrap_or(false) == false {
                    let resolved = taxonomy::resolve_category_in_tree(
                        &category,
                        sub.as_deref(),
                        &nodes,
                    );
                    if resolved.matched {
                        if let Some(cid) = resolved.category_id {
                            jsonutil::set_str(item, "categoryId", &cid);
                            if let Some(sid) = resolved.subcategory_id {
                                jsonutil::set_str(item, "subcategoryId", &sid);
                            }
                            local_changed = true;
                        }
                    }
                }
            }
        }
        local_changed
    };

    changed |= migrate_items(state, "videos", "caption", true);
    changed |= migrate_items(state, "products", "name", true);

    // keywords
    if let Some(items) = state.get_mut("keywords").and_then(|x| x.as_array_mut()) {
        for item in items.iter_mut() {
            let category = match item.get("category").and_then(|c| c.as_str()) {
                Some(c) if !c.is_empty() => c.to_string(),
                _ => continue,
            };
            let sub = item.get("subCategory").and_then(|c| c.as_str()).map(String::from);
            let text = item.get("keyword").and_then(|c| c.as_str()).map(String::from);
            let mapped = taxonomy::map_legacy_item_category(&category, sub.as_deref(), text.as_deref());
            if mapped.migrated {
                jsonutil::set_str(item, "category", &mapped.category);
                if let Some(cid) = mapped.category_id {
                    if item.get("categoryId").and_then(|x| x.as_str()).unwrap_or("").is_empty() {
                        jsonutil::set_str(item, "categoryId", &cid);
                    }
                }
                changed = true;
            }
        }
    }

    // productViewRecords.campaign.kategori
    if let Some(records) = state.get_mut("productViewRecords").and_then(|x| x.as_object_mut()) {
        for (_k, pv) in records.iter_mut() {
            let kategori = pv
                .get("campaign")
                .and_then(|c| c.get("kategori"))
                .and_then(|x| x.as_str())
                .map(String::from);
            if let Some(kat) = kategori {
                let sub = pv
                    .get("campaign")
                    .and_then(|c| c.get("subCategory"))
                    .and_then(|x| x.as_str())
                    .map(String::from);
                let analisis = pv
                    .get("campaign")
                    .and_then(|c| c.get("analisis"))
                    .and_then(|x| x.as_str())
                    .map(String::from);
                let mapped = taxonomy::map_legacy_item_category(&kat, sub.as_deref(), analisis.as_deref());
                if mapped.migrated {
                    if let Some(c) = pv.get_mut("campaign") {
                        jsonutil::set_str(c, "kategori", &mapped.category);
                        changed = true;
                    }
                }
            }
        }
    }

    changed
}

fn nodes_from_state(state: &Value) -> Vec<CategoryNode> {
    state
        .get("categories")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|n| serde_json::from_value::<CategoryNode>(n.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Port addSyncLog() — push depan, cap 100.
pub fn add_sync_log(state: &mut Value, entry: Value) {
    let id = format!(
        "log_{}_{}",
        chrono::Utc::now().timestamp_millis(),
        hex::encode({
            use rand::RngCore;
            let mut b = [0u8; 3];
            rand::thread_rng().fill_bytes(&mut b);
            b
        })
    );
    let mut full = Map::new();
    full.insert("id".into(), Value::String(id));
    full.insert("timestamp".into(), Value::String(jsonutil::now_iso()));
    if let Some(o) = entry.as_object() {
        for (k, v) in o {
            full.insert(k.clone(), v.clone());
        }
    }
    if let Some(arr) = state.get_mut("syncLogs").and_then(|x| x.as_array_mut()) {
        arr.insert(0, Value::Object(full));
        if arr.len() > 100 {
            arr.truncate(100);
        }
    }
}

fn prune_idempotency(state: &mut Value) {
    let records = match state.get("idempotencyRecords").and_then(|x| x.as_object()) {
        Some(o) => o.clone(),
        None => return,
    };
    if records.len() <= 500 {
        return;
    }
    let cutoff = now_ms() - 24 * 60 * 60 * 1000;
    let mut kept = Map::new();
    for (k, v) in records {
        let created = v.get("createdAt").and_then(|x| x.as_str()).and_then(jsonutil::parse_iso_ms).unwrap_or(0);
        if created >= cutoff {
            kept.insert(k, v);
        }
    }
    if let Some(o) = state.as_object_mut() {
        o.insert("idempotencyRecords".into(), Value::Object(kept));
    }
}

/// Port getWorkspaceSnapshot().
pub fn get_workspace_snapshot_value(state: &Value) -> Value {
    let active: Vec<Value> = state
        .get("categories")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|c| {
                    jsonutil::get_bool(c, "isActive").unwrap_or(false)
                        && jsonutil::get_str_or(c, "status", "") == "active"
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    json!({
        "categories": active,
        "videos": state.get("videos").cloned().unwrap_or(json!([])),
        "products": state.get("products").cloned().unwrap_or(json!([])),
        "keywords": state.get("keywords").cloned().unwrap_or(json!([])),
        "productViewRecords": state.get("productViewRecords").cloned().unwrap_or(json!({})),
        "syncVersion": state.get("syncVersion").cloned().unwrap_or(Value::from(1)),
        "updatedAt": state.get("updatedAt").cloned().unwrap_or(Value::String(jsonutil::now_iso())),
    })
}

/// Port getAdminOverview().
pub fn get_admin_overview_value(state: &Value, python_available: bool) -> Value {
    let now = now_ms();
    let users_typed: Vec<crate::types::RegisteredUserInternal> = state
        .get("users")
        .and_then(|u| u.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|u| serde_json::from_value(u.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    let public_users: Vec<Value> = users_typed
        .iter()
        .map(|u| serde_json::to_value(auth::sanitize_user_for_admin(u, now)).unwrap_or(Value::Null))
        .collect();
    let active_users = public_users
        .iter()
        .filter(|u| jsonutil::get_str_or(u, "status", "") == "active" && !jsonutil::get_bool(u, "isExpired").unwrap_or(false))
        .count() as i64;
    let expired_users = public_users
        .iter()
        .filter(|u| jsonutil::get_bool(u, "isExpired").unwrap_or(false))
        .count() as i64;

    let categories = state.get("categories").cloned().unwrap_or(json!([]));
    let videos = state.get("videos").cloned().unwrap_or(json!([]));
    let products = state.get("products").cloned().unwrap_or(json!([]));
    let keywords = state.get("keywords").cloned().unwrap_or(json!([]));
    let pvr = state.get("productViewRecords").cloned().unwrap_or(json!({}));

    let nodes: Vec<CategoryNode> = categories
        .as_array()
        .map(|a| a.iter().filter_map(|n| serde_json::from_value(n.clone()).ok()).collect())
        .unwrap_or_default();
    let tree = taxonomy::build_category_tree_with_counts(
        &nodes,
        videos.as_array().unwrap_or(&vec![]),
        products.as_array().unwrap_or(&vec![]),
        keywords.as_array().unwrap_or(&vec![]),
        true,
        true,
    );

    let import_history: Vec<Value> = state
        .get("importHistory")
        .and_then(|x| x.as_array())
        .map(|a| a.iter().take(30).cloned().collect())
        .unwrap_or_default();
    let mapping_profiles: Vec<Value> = state
        .get("mappingProfiles")
        .and_then(|x| x.as_object())
        .map(|o| o.values().cloned().collect())
        .unwrap_or_default();

    json!({
        "users": public_users,
        "categories": categories,
        "categoryTree": tree,
        "stats": {
            "totalUsers": public_users.len() as i64,
            "activeUsers": active_users,
            "expiredUsers": expired_users,
            "videosCount": videos.as_array().map(|a| a.len()).unwrap_or(0) as i64,
            "productsCount": products.as_array().map(|a| a.len()).unwrap_or(0) as i64,
            "keywordsCount": keywords.as_array().map(|a| a.len()).unwrap_or(0) as i64,
            "productViewCount": pvr.as_object().map(|o| o.len()).unwrap_or(0) as i64,
            "syncVersion": state.get("syncVersion").cloned().unwrap_or(Value::from(1)),
            "pythonAvailable": python_available,
            "updatedAt": state.get("updatedAt").cloned().unwrap_or(Value::String(jsonutil::now_iso())),
        },
        "videos": videos,
        "products": products,
        "keywords": keywords,
        "productViewRecords": pvr,
        "syncLogs": state.get("syncLogs").cloned().unwrap_or(json!([])),
        "importHistory": import_history,
        "mappingProfiles": mapping_profiles,
    })
}

/// Port listCategories() untuk route /api/categories — bentuk publik + tree.
pub fn list_categories_public(state: &Value) -> Value {
    let nodes_all: Vec<CategoryNode> = nodes_from_state(state);
    let videos: Vec<Value> = state.get("videos").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let products: Vec<Value> = state.get("products").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let keywords: Vec<Value> = state.get("keywords").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let tree = taxonomy::build_category_tree_with_counts(&nodes_all, &videos, &products, &keywords, false, false);

    let public_node = |n: &CategoryNode| {
        json!({
            "id": n.id,
            "parentId": n.parent_id,
            "name": n.name,
            "slug": n.slug,
            "sortOrder": n.sort_order,
            "isActive": n.is_active,
            "status": n.status,
            "visualKey": n.visual_key,
        })
    };

    let public_nodes: Vec<Value> = nodes_all.iter().map(public_node).collect();
    let public_tree: Vec<Value> = tree
        .iter()
        .map(|g| {
            json!({
                "main": public_node(&g.main),
                "subcategories": g.subcategories.iter().map(|s| {
                    let mut obj = public_node(&s.node);
                    if let Some(o) = obj.as_object_mut() {
                        o.insert("counts".into(), serde_json::to_value(&s.counts).unwrap_or(json!({})));
                    }
                    obj
                }).collect::<Vec<Value>>(),
                "counts": serde_json::to_value(&g.counts).unwrap_or(json!({})),
            })
        })
        .collect();

    json!({
        "nodes": public_nodes,
        "tree": public_tree,
        "syncVersion": state.get("syncVersion").cloned().unwrap_or(Value::from(1)),
    })
}

/// Port getWibDayWindow() -> (start_ms, end_ms, key).
pub fn get_wib_day_window(now_ms_v: i64) -> (i64, i64, String) {
    const WIB_OFFSET_MS: i64 = 7 * 60 * 60 * 1000;
    let shifted = now_ms_v + WIB_OFFSET_MS;
    let dt = chrono::DateTime::from_timestamp_millis(shifted).unwrap_or_else(chrono::Utc::now);
    let date = dt.date_naive();
    let day_start = date
        .and_hms_opt(0, 0, 0)
        .map(|d| d.and_utc().timestamp_millis())
        .unwrap_or(0);
    (
        day_start - WIB_OFFSET_MS,
        day_start + 86_400_000 - WIB_OFFSET_MS,
        format!("{}", date.format("%Y-%m-%d")),
    )
}

pub fn get_daily_request_limit(state: &Value) -> i64 {
    if let Ok(env_limit) = std::env::var("MAX_DAILY_PRODUCT_REQUESTS") {
        if let Ok(n) = env_limit.trim().parse::<f64>() {
            if n.is_finite() && n > 0.0 {
                return n.floor() as i64;
            }
        }
    }
    state
        .get("settings")
        .and_then(|s| s.get("dailyProductRequestLimit"))
        .and_then(|x| x.as_i64())
        .filter(|n| *n > 0)
        .unwrap_or(10)
}

pub fn set_daily_request_limit(app: &AppState, limit: f64) -> Result<i64, ApiError> {
    let clean = (limit.round() as i64).clamp(1, 100);
    mutate_store(
        app,
        json!({"type": "admin_updated", "section": "users"}),
        |v| {
            jsonutil::set_i64(v, "dailyProductRequestLimit-placeholder", 0); // noop guard
            if let Some(o) = v.as_object_mut() {
                let settings = o.entry("settings".to_string()).or_insert_with(|| json!({}));
                if let Some(so) = settings.as_object_mut() {
                    so.insert("dailyProductRequestLimit".into(), Value::from(clean));
                }
            }
            add_sync_log(
                v,
                json!({
                    "section": "users",
                    "action": "update",
                    "summary": format!("Batas harian request produk diubah menjadi {}", clean),
                    "count": 1,
                    "engine": "typescript",
                }),
            );
            clean
        },
    )?;
    Ok(clean)
}

pub fn count_user_requests_today(state: &Value, user_id: &str) -> (i64, i64, String) {
    let (start, end, _key) = get_wib_day_window(now_ms());
    let used = state
        .get("productRequests")
        .and_then(|r| r.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|r| {
                    jsonutil::get_str_or(r, "userId", "") == user_id
                        && parse_iso_or_now(r.get("createdAt").and_then(|x| x.as_str()).map(|s| s)) >= start
                        && parse_iso_or_now(r.get("createdAt").and_then(|x| x.as_str()).map(|s| s)) < end
                })
                .count() as i64
        })
        .unwrap_or(0);
    let limit = get_daily_request_limit(state);
    let (_, end_ms, _) = get_wib_day_window(now_ms());
    (used, limit, jsonutil::epoch_ms_to_iso(end_ms))
}

pub fn extract_product_id_from_input(raw: &str) -> String {
    let text = raw.trim();
    if text.is_empty() {
        return String::new();
    }
    let re_product = regex::Regex::new(r"/product/(\d{8,24})").expect("re");
    if let Some(m) = re_product.captures(text) {
        return m[1].to_string();
    }
    let re_digits = regex::Regex::new(r"(\d{8,24})").expect("re");
    re_digits
        .captures(text)
        .map(|m| m[1].to_string())
        .unwrap_or_default()
}

/// Port isProductDataAvailable().
pub fn is_product_data_available(state: &Value, product_id: &str) -> bool {
    let has = |key: &str, field: &str| -> bool {
        state
            .get(key)
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter().any(|item| {
                    jsonutil::get_str_or(item, field, "") == product_id
                })
            })
            .unwrap_or(false)
    };
    if has("products", "id") {
        return true;
    }
    if has("keywords", "productId") {
        return true;
    }
    if has("videos", "productId") {
        return true;
    }
    state
        .get("productViewRecords")
        .and_then(|x| x.as_object())
        .map(|o| o.contains_key(product_id))
        .unwrap_or(false)
}

pub fn normalize_request_types(input: Option<&Value>) -> Vec<String> {
    let allowed = ["keyword_volume", "related_content", "product_view"];
    let mut out: Vec<String> = Vec::new();
    if let Some(arr) = input.and_then(|x| x.as_array()) {
        for v in arr {
            let s = v.as_str().unwrap_or_default().trim().to_lowercase();
            if allowed.contains(&s.as_str()) && !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

pub struct CreateRequestOutcome {
    pub status: u16,
    pub body: Value,
}

/// Port createProductRequest().
pub fn create_product_request(
    app: &AppState,
    user_id: &str,
    product_id_raw: &str,
    product_url_raw: &str,
    request_types_raw: Option<&Value>,
    note_raw: &str,
) -> Result<CreateRequestOutcome, ApiError> {
    let state = load_store(app)?;
    let product_id = extract_product_id_from_input(if product_id_raw.is_empty() {
        product_url_raw
    } else {
        product_id_raw
    });
    if product_id.is_empty() {
        return Ok(CreateRequestOutcome {
            status: 400,
            body: json!({"ok": false, "error": "Product ID atau URL TikTok Shop tidak valid (8-24 digit)."}),
        });
    }
    let request_types = normalize_request_types(request_types_raw);
    if request_types.is_empty() {
        return Ok(CreateRequestOutcome {
            status: 400,
            body: json!({"ok": false, "error": "Pilih minimal satu jenis data (Keyword volume, Konten relevan, atau Product view)."}),
        });
    }
    let note: String = note_raw.trim().chars().take(280).collect();

    if is_product_data_available(&state, &product_id) {
        let (used, limit, reset_at) = count_user_requests_today(&state, user_id);
        return Ok(CreateRequestOutcome {
            status: 200,
            body: json!({"ok": true, "available": true, "used": used, "limit": limit, "resetAt": reset_at}),
        });
    }

    let (used, limit, reset_at) = count_user_requests_today(&state, user_id);
    if used >= limit {
        return Ok(CreateRequestOutcome {
            status: 429,
            body: json!({
                "ok": false,
                "error": format!("Batas {} permintaan per hari tercapai. Reset pukul 00:00 WIB.", limit),
                "remaining": 0,
                "limit": limit,
                "resetAt": reset_at,
            }),
        });
    }

    let request_id = format!(
        "req_{}_{}",
        chrono::Utc::now().timestamp_millis(),
        hex::encode({
            use rand::RngCore;
            let mut b = [0u8; 3];
            rand::thread_rng().fill_bytes(&mut b);
            b
        })
    );
    let now = jsonutil::now_iso();
    let product_url_trunc: String = product_url_raw.chars().take(500).collect();

    let outcome = mutate_store(
        app,
        json!({
            "type": "request_updated",
            "section": "users",
            "userId": user_id,
            "ids": [request_id],
        }),
        |v| {
            let request = json!({
                "id": request_id,
                "userId": user_id,
                "productId": product_id,
                "productUrlRaw": product_url_trunc,
                "requestTypes": request_types,
                "note": note,
                "status": "pending",
                "adminNote": "",
                "publicNote": "",
                "createdAt": now,
                "resolvedAt": Value::Null,
                "fulfilledByBatchId": Value::Null,
            });
            if let Some(arr) = v.get_mut("productRequests").and_then(|x| x.as_array_mut()) {
                arr.push(request.clone());
            } else if let Some(o) = v.as_object_mut() {
                o.insert("productRequests".into(), json!([request.clone()]));
            }
            add_sync_log(
                v,
                json!({
                    "section": "bulk-import",
                    "action": "create",
                    "summary": format!("Permintaan produk {} ({})", product_id, request_types.join(", ")),
                    "count": 1,
                    "engine": "typescript",
                    "actor": user_id,
                    "targetId": request_id,
                    "result": "success",
                }),
            );
            request
        },
    )?;

    Ok(CreateRequestOutcome {
        status: 201,
        body: json!({
            "ok": true,
            "available": false,
            "request": outcome,
            "remaining": limit - used - 1,
            "limit": limit,
            "resetAt": reset_at,
        }),
    })
}

/// Port listMyProductRequests().
pub fn list_my_product_requests(state: &Value, user_id: &str) -> Vec<Value> {
    let mut mine: Vec<Value> = state
        .get("productRequests")
        .and_then(|x| x.as_array())
        .map(|arr| arr.iter().filter(|r| jsonutil::get_str_or(r, "userId", "") == user_id).cloned().collect())
        .unwrap_or_default();
    mine.sort_by_key(|r| -parse_iso_or_now(r.get("createdAt").and_then(|x| x.as_str())));
    mine.into_iter()
        .map(|r| {
            let mut o = r;
            if let Some(obj) = o.as_object_mut() {
                obj.remove("userId");
                obj.remove("adminNote");
            }
            o
        })
        .collect()
}

/// Port validateActiveAdminSession().
pub fn validate_active_admin_session(state: &Value, token_version: Option<i64>) -> Result<(), String> {
    let current_tv = state.get("adminTokenVersion").and_then(|x| x.as_i64()).unwrap_or(1);
    if let Some(tv) = token_version {
        if tv != current_tv {
            return Err("Sesi Administrator telah berakhir karena Admin Secret Key dirotasi.".into());
        }
    }
    Ok(())
}

/// Port validateActiveMemberSession() -> Ok(PublicUserRecord) atau Err((reason, code)).
pub fn validate_active_member_session(
    state: &Value,
    user_id: &str,
    token_version: Option<i64>,
) -> Result<crate::types::PublicUserRecord, (String, String)> {
    let found = state
        .get("users")
        .and_then(|u| u.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|u| jsonutil::get_str_or(u, "id", "") == user_id)
                .cloned()
        });
    let Some(found) = found else {
        return Err(("Akun sudah dihapus oleh Admin.".into(), "USER_DELETED".into()));
    };
    if jsonutil::get_str_or(&found, "status", "active") != "active" {
        return Err(("Akses akun dinonaktifkan oleh Admin.".into(), "USER_REVOKED".into()));
    }
    let current_tv = found.get("tokenVersion").and_then(|x| x.as_i64()).unwrap_or(1);
    if let Some(tv) = token_version {
        if tv != current_tv {
            return Err((
                "Sesi Anda telah dihentikan karena Secret Key akun diganti oleh Admin.".into(),
                "TOKEN_VERSION_MISMATCH".into(),
            ));
        }
    }
    let typed: crate::types::RegisteredUserInternal = serde_json::from_value(found)
        .map_err(|_| ("Data akun tidak valid.".to_string(), "USER_DELETED".to_string()))?;
    let (remaining, is_expired) = auth::compute_remaining_days(&typed.expires_at, now_ms());
    if is_expired {
        return Err(("Durasi akses Anda telah berakhir.".into(), "ACCESS_EXPIRED".into()));
    }
    let _ = remaining;
    Ok(auth::sanitize_user_for_admin(&typed, now_ms()))
}
