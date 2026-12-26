//! Tipe inti yang di-share antar modul. Data katalog besar (videos/products/keywords/
//! productViewRecords/syncLogs/importHistory/mappingProfiles) disimpan sebagai
//! `serde_json::Value` passthrough agar paritas field 100% terjaga.
//! Entitas yang dimutasi logika server memakai struct typed.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub fn default_true() -> bool {
    true
}

pub fn default_status() -> String {
    "active".into()
}

pub fn default_source() -> String {
    "seed".into()
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CategoryNode {
    pub id: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub sort_order: i64,
    #[serde(default = "default_true")]
    pub is_active: bool,
    #[serde(default = "default_status")]
    pub status: String,
    #[serde(default = "default_source")]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_auto_created: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visual_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct CategoryCounts {
    #[serde(default)]
    pub videos: i64,
    #[serde(default)]
    pub products: i64,
    #[serde(default)]
    pub keywords: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SubcategoryWithCounts {
    #[serde(flatten)]
    pub node: CategoryNode,
    pub counts: CategoryCounts,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CategoryGroup {
    pub main: CategoryNode,
    pub subcategories: Vec<SubcategoryWithCounts>,
    pub counts: CategoryCounts,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct LegacyCategoryMap {
    #[serde(rename = "migrated")]
    pub migrated: bool,
    #[serde(rename = "category")]
    pub category: String,
    #[serde(rename = "subCategory", skip_serializing_if = "Option::is_none")]
    pub sub_category: Option<String>,
    #[serde(rename = "categoryId", skip_serializing_if = "Option::is_none")]
    pub category_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CategoryResolveResult {
    #[serde(rename = "matched")]
    pub matched: bool,
    #[serde(rename = "categoryId", skip_serializing_if = "Option::is_none")]
    pub category_id: Option<String>,
    #[serde(rename = "subcategoryId", skip_serializing_if = "Option::is_none")]
    pub subcategory_id: Option<String>,
    #[serde(rename = "matchedBy", skip_serializing_if = "Option::is_none")]
    pub matched_by: Option<String>,
    #[serde(rename = "reason", skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredUserInternal {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_key_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_key_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_key_masked: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_version: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    #[serde(default = "default_duration")]
    pub duration_days: i64,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    pub expires_at: String,
    #[serde(default = "default_status")]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_login_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn default_duration() -> i64 {
    30
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PublicUserRecord {
    pub id: String,
    pub name: String,
    pub email: String,
    pub phone: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_key_masked: Option<String>,
    pub has_secret_key: bool,
    pub key_mode: String,
    pub auth_method: String,
    pub token_version: i64,
    pub version: i64,
    pub duration_days: i64,
    pub created_at: String,
    pub updated_at: String,
    pub expires_at: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_login_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub remaining_days: i64,
    pub is_expired: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProductRequest {
    pub id: String,
    #[serde(rename = "userId")]
    pub user_id: String,
    #[serde(rename = "productId")]
    pub product_id: String,
    #[serde(rename = "productUrlRaw")]
    pub product_url_raw: String,
    #[serde(rename = "requestTypes", default)]
    pub request_types: Vec<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default = "default_status")]
    pub status: String,
    #[serde(default)]
    pub admin_note: String,
    pub created_at: String,
    #[serde(default)]
    pub resolved_at: Option<String>,
    #[serde(default, rename = "fulfilledByBatchId")]
    pub fulfilled_by_batch_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_note: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SessionUser {
    pub id: String,
    pub role: String,
    pub name: String,
    pub identifier: String,
    #[serde(rename = "expiresAt")]
    pub expires_at: Option<String>,
    #[serde(rename = "remainingDays")]
    pub remaining_days: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SyncBusEvent {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "syncVersion")]
    pub sync_version: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<String>>,
    #[serde(default, rename = "userId", skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    pub timestamp: String,
}

/// Payload token sesi (JWT-like HS256).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SessionTokenPayload {
    pub sub: String,
    pub role: String,
    pub tv: i64,
    pub iat: i64,
    pub exp: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProductViewCatalogEntry {
    #[serde(rename = "product_id")]
    pub product_id: String,
    pub campaign: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_product_view: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Value>,
    pub updated_at: String,
}

pub type Json = Value;
