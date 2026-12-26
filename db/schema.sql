-- Katalis TikTok Affiliate Research PostgreSQL Schema
-- Menjalankan skema ini membuat tabel persisten untuk akun klien, katalog, staging, profil pemetaan, dan histori impor.

CREATE TABLE IF NOT EXISTS store_meta (
  id SMALLINT PRIMARY KEY DEFAULT 1 CHECK (id = 1),
  admin_credential_hash TEXT,
  admin_token_version INTEGER NOT NULL DEFAULT 1,
  sync_version INTEGER NOT NULL DEFAULT 1,
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS users (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  email TEXT NOT NULL DEFAULT '',
  phone TEXT NOT NULL DEFAULT '',
  secret_key_hash TEXT,
  secret_key_fingerprint TEXT UNIQUE,
  secret_key_masked TEXT,
  key_mode TEXT NOT NULL DEFAULT 'auto',
  auth_method TEXT NOT NULL DEFAULT 'secret_key',
  token_version INTEGER NOT NULL DEFAULT 1,
  version INTEGER NOT NULL DEFAULT 1,
  duration_days INTEGER NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  expires_at TIMESTAMPTZ NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('active', 'revoked')),
  last_login_at TIMESTAMPTZ,
  note TEXT
);

CREATE INDEX IF NOT EXISTS idx_users_email ON users (email) WHERE email <> '';
CREATE INDEX IF NOT EXISTS idx_users_phone ON users (phone) WHERE phone <> '';

CREATE TABLE IF NOT EXISTS categories (
  id TEXT PRIMARY KEY,
  parent_id TEXT REFERENCES categories(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  slug TEXT NOT NULL,
  sort_order INTEGER NOT NULL DEFAULT 100,
  is_active BOOLEAN NOT NULL DEFAULT TRUE,
  status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'hidden', 'pending_review')),
  source TEXT NOT NULL DEFAULT 'seed' CHECK (source IN ('seed', 'admin', 'auto')),
  is_auto_created BOOLEAN NOT NULL DEFAULT FALSE,
  visual_key TEXT,
  aliases JSONB NOT NULL DEFAULT '[]'::jsonb,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_categories_root_slug ON categories (slug) WHERE parent_id IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_categories_child_slug ON categories (parent_id, slug) WHERE parent_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_categories_parent_sort ON categories (parent_id, sort_order);

CREATE TABLE IF NOT EXISTS videos (
  id TEXT PRIMARY KEY,
  type TEXT NOT NULL CHECK (type IN ('video', 'photo')),
  caption TEXT NOT NULL,
  creator_handle TEXT NOT NULL,
  published_at TEXT NOT NULL,
  posted_at TIMESTAMPTZ,
  duration TEXT NOT NULL,
  duration_seconds INTEGER NOT NULL,
  label TEXT,
  is_ad BOOLEAN NOT NULL DEFAULT FALSE,
  sale_status TEXT,
  source TEXT NOT NULL,
  category TEXT NOT NULL,
  sub_category TEXT,
  category_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
  subcategory_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
  views INTEGER NOT NULL DEFAULT 0,
  likes INTEGER NOT NULL DEFAULT 0,
  comments INTEGER NOT NULL DEFAULT 0,
  shares INTEGER NOT NULL DEFAULT 0,
  engagement_rate DOUBLE PRECISION,
  sales INTEGER NOT NULL DEFAULT 0,
  estimated_gmv BIGINT,
  product_id TEXT NOT NULL DEFAULT '',
  image TEXT,
  thumbnail_key TEXT,
  thumbnail_status TEXT NOT NULL DEFAULT 'missing'
    CHECK (thumbnail_status IN ('pending', 'ready', 'failed', 'missing')),
  thumbnail_source TEXT CHECK (thumbnail_source IN ('upload', 'url', 'oembed', 'manual', 'cdn')),
  thumbnail_updated_at TIMESTAMPTZ,
  visual_key TEXT NOT NULL,
  tiktok_url TEXT NOT NULL,
  auto_categorized BOOLEAN NOT NULL DEFAULT FALSE,
  category_reason TEXT,
  category_source TEXT,
  shop_verified BOOLEAN NOT NULL DEFAULT FALSE,
  validation_status TEXT,
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_videos_category ON videos (category);
CREATE INDEX IF NOT EXISTS idx_videos_category_sub ON videos (category, sub_category);
CREATE INDEX IF NOT EXISTS idx_videos_category_id ON videos (category_id);
CREATE INDEX IF NOT EXISTS idx_videos_subcategory_id ON videos (subcategory_id);
CREATE INDEX IF NOT EXISTS idx_videos_product_id ON videos (product_id) WHERE product_id <> '';
CREATE INDEX IF NOT EXISTS idx_videos_thumbnail_status ON videos (thumbnail_status);

CREATE TABLE IF NOT EXISTS products (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  category TEXT NOT NULL,
  subcategory TEXT NOT NULL DEFAULT 'General',
  sub_category TEXT,
  category_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
  subcategory_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
  shop_name TEXT NOT NULL DEFAULT '—',
  price BIGINT,
  rating DOUBLE PRECISION,
  commission DOUBLE PRECISION,
  views INTEGER,
  units_sold INTEGER,
  estimated_gmv BIGINT,
  sales_growth DOUBLE PRECISION,
  conversion_rate DOUBLE PRECISION,
  affiliate_creators INTEGER,
  trending_rank INTEGER,
  badge TEXT,
  description TEXT NOT NULL DEFAULT '',
  tiktok_shop_url TEXT NOT NULL,
  image TEXT,
  price_min BIGINT,
  price_max BIGINT,
  thumbnail_key TEXT,
  thumbnail_status TEXT NOT NULL DEFAULT 'missing'
    CHECK (thumbnail_status IN ('pending', 'ready', 'failed', 'missing')),
  thumbnail_source TEXT CHECK (thumbnail_source IN ('upload', 'url', 'oembed', 'manual', 'cdn')),
  thumbnail_updated_at TIMESTAMPTZ,
  visual_key TEXT NOT NULL,
  gallery JSONB NOT NULL DEFAULT '[]'::jsonb,
  added_at TEXT NOT NULL,
  historical_data JSONB,
  creators JSONB NOT NULL DEFAULT '[]'::jsonb,
  auto_categorized BOOLEAN NOT NULL DEFAULT FALSE,
  category_reason TEXT,
  category_source TEXT,
  shop_verified BOOLEAN NOT NULL DEFAULT FALSE,
  validation_status TEXT,
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_products_category ON products (category);
CREATE INDEX IF NOT EXISTS idx_products_category_sub ON products (category, sub_category);
CREATE INDEX IF NOT EXISTS idx_products_category_id ON products (category_id);
CREATE INDEX IF NOT EXISTS idx_products_subcategory_id ON products (subcategory_id);
CREATE INDEX IF NOT EXISTS idx_products_product_id ON products (id);
CREATE INDEX IF NOT EXISTS idx_products_thumbnail_status ON products (thumbnail_status);

CREATE TABLE IF NOT EXISTS keywords (
  id TEXT PRIMARY KEY,
  product_id TEXT,
  keyword TEXT NOT NULL,
  category TEXT,
  sub_category TEXT,
  category_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
  subcategory_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
  market TEXT,
  periode TEXT,
  relevance TEXT,
  relevance_score INTEGER,
  estimated_volume INTEGER,
  growth DOUBLE PRECISION,
  competition TEXT,
  related_content_count INTEGER,
  demand_index INTEGER,
  supply_index INTEGER,
  keyword_gap_score INTEGER,
  opportunity_score INTEGER,
  trend JSONB,
  is_long_tail BOOLEAN NOT NULL DEFAULT FALSE,
  related_keywords JSONB NOT NULL DEFAULT '[]'::jsonb,
  suggested_angles JSONB NOT NULL DEFAULT '[]'::jsonb,
  auto_categorized BOOLEAN NOT NULL DEFAULT FALSE,
  category_reason TEXT,
  category_source TEXT,
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_keywords_scope_kw ON keywords (COALESCE(product_id, 'global'), LOWER(keyword));

CREATE TABLE IF NOT EXISTS product_view_records (
  product_id TEXT PRIMARY KEY,
  campaign JSONB NOT NULL,
  custom_product_view JSONB,
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS mapping_profiles (
  profile_key TEXT PRIMARY KEY,
  source_name TEXT NOT NULL,
  header_signature TEXT NOT NULL,
  section_hint TEXT,
  column_map JSONB NOT NULL,
  updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS import_history (
  id TEXT PRIMARY KEY,
  batch_id TEXT NOT NULL,
  actor TEXT NOT NULL,
  source_name TEXT NOT NULL,
  total_rows INTEGER NOT NULL,
  saved_count INTEGER NOT NULL,
  new_count INTEGER NOT NULL,
  updated_count INTEGER NOT NULL,
  skipped_count INTEGER NOT NULL,
  review_count INTEGER NOT NULL,
  invalid_count INTEGER NOT NULL,
  sync_version_after INTEGER NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('committed', 'rolled_back')),
  sections_committed JSONB,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS sync_logs (
  id TEXT PRIMARY KEY,
  section TEXT NOT NULL,
  action TEXT NOT NULL,
  summary TEXT NOT NULL,
  count INTEGER NOT NULL DEFAULT 0,
  engine TEXT NOT NULL,
  actor TEXT,
  target_id TEXT,
  result TEXT,
  timestamp TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS idempotency_records (
  key TEXT PRIMARY KEY,
  action TEXT NOT NULL,
  resource_id TEXT NOT NULL,
  status INTEGER NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);


CREATE TABLE IF NOT EXISTS product_requests (
  id TEXT PRIMARY KEY,
  user_id TEXT NOT NULL,
  product_id TEXT NOT NULL,
  product_url_raw TEXT NOT NULL DEFAULT '',
  request_types JSONB NOT NULL DEFAULT '[]'::jsonb,
  note TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'pending'
    CHECK (status IN ('pending', 'processing', 'available', 'rejected')),
  admin_note TEXT NOT NULL DEFAULT '',
  public_note TEXT NOT NULL DEFAULT '',
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  resolved_at TIMESTAMPTZ,
  fulfilled_by_batch_id TEXT
);

CREATE INDEX IF NOT EXISTS idx_product_requests_user_created
  ON product_requests (user_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_product_requests_product_status
  ON product_requests (product_id, status);
