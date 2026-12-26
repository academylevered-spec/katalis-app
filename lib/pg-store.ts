import fs from 'node:fs';
import path from 'node:path';
import { Pool, type PoolClient } from 'pg';
import { buildSeedCategoryNodes, mapLegacyItemCategory } from './categories';
import type {
  CategoryNode,
  ContentItem,
  ImportHistoryEntry,
  KeywordItem,
  MappingProfile,
  ProductItem,
  ProductViewCatalogEntry,
  RegisteredUserInternal,
  SyncLogEntry,
} from './types';

declare global {
  var __katalisPgPool: Pool | undefined;
}

export function isPgConfigured(): boolean {
  const raw = process.env.DATABASE_URL?.trim();
  if (!raw) return false;
  // Hanya scheme Postgres yang valid. URL lain (mis. file:, mysql:, sqlite:)
  // tidak boleh dianggap sebagai Postgres agar sistem jatuh ke store JSON
  // alih-alih gagal konek berulang-ulang.
  return /^postgres(ql)?:\/\//i.test(raw);
}

export function getPgPool(): Pool {
  const connectionString = process.env.DATABASE_URL?.trim();
  if (!connectionString) {
    throw new Error('DATABASE_URL belum dikonfigurasi.');
  }
  if (!globalThis.__katalisPgPool) {
    globalThis.__katalisPgPool = new Pool({
      connectionString,
      max: 10,
      idleTimeoutMillis: 30_000,
      connectionTimeoutMillis: 10_000,
    });
  }
  return globalThis.__katalisPgPool;
}

export async function withPgTransaction<T>(
  fn: (client: PoolClient) => Promise<T>
): Promise<T> {
  const client = await getPgPool().connect();
  try {
    await client.query('BEGIN');
    const result = await fn(client);
    await client.query('COMMIT');
    return result;
  } catch (err) {
    await client.query('ROLLBACK').catch(() => {});
    throw err;
  } finally {
    client.release();
  }
}

export async function ensurePgSchema(): Promise<void> {
  const pool = getPgPool();
  const schemaPath = path.resolve(process.cwd(), 'db', 'schema.sql');
  const sql = fs.readFileSync(schemaPath, 'utf8');
  await pool.query(sql);

  const migrationsDir = path.resolve(process.cwd(), 'db', 'migrations');
  if (fs.existsSync(migrationsDir)) {
    const files = fs
      .readdirSync(migrationsDir)
      .filter((f) => f.endsWith('.sql'))
      .sort();
    for (const file of files) {
      const mSql = fs.readFileSync(path.join(migrationsDir, file), 'utf8');
      await pool.query(mSql);
    }
  }
}

export async function seedCategoriesTx(client: PoolClient): Promise<void> {
  const seeds = buildSeedCategoryNodes();
  for (const c of seeds) {
    await client.query(
      `INSERT INTO categories (
        id, parent_id, name, slug, sort_order, is_active, status,
        is_auto_created, source, visual_key, aliases, created_at, updated_at
      ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11::jsonb,$12,$13)
      ON CONFLICT (id) DO NOTHING`,
      [
        c.id,
        c.parentId,
        c.name,
        c.slug,
        c.sortOrder,
        c.isActive,
        c.status,
        Boolean(c.isAutoCreated),
        c.source ?? (c.isAutoCreated ? 'auto' : 'seed'),
        c.visualKey ?? 'video_skincare',
        JSON.stringify(c.aliases ?? []),
        c.createdAt ?? new Date().toISOString(),
        c.updatedAt ?? new Date().toISOString(),
      ]
    );
  }
}

export async function upsertCategoriesTx(
  client: PoolClient,
  categories: CategoryNode[]
): Promise<void> {
  // Insert parents first, then children to preserve foreign-key ordering
  const sorted = [
    ...categories.filter((c) => c.parentId === null),
    ...categories.filter((c) => c.parentId !== null),
  ];
  for (const c of sorted) {
    await client.query(
      `INSERT INTO categories (
        id, parent_id, name, slug, sort_order, is_active, status,
        is_auto_created, source, visual_key, aliases, created_at, updated_at
      ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11::jsonb,$12,$13)
      ON CONFLICT (id) DO UPDATE SET
        parent_id = EXCLUDED.parent_id,
        name = EXCLUDED.name,
        sort_order = EXCLUDED.sort_order,
        is_active = EXCLUDED.is_active,
        status = EXCLUDED.status,
        is_auto_created = EXCLUDED.is_auto_created,
        source = EXCLUDED.source,
        visual_key = EXCLUDED.visual_key,
        aliases = EXCLUDED.aliases,
        updated_at = NOW()`,
      [
        c.id,
        c.parentId,
        c.name,
        c.slug,
        c.sortOrder,
        c.isActive,
        c.status,
        Boolean(c.isAutoCreated),
        c.source ?? (c.isAutoCreated ? 'auto' : 'seed'),
        c.visualKey ?? 'video_skincare',
        JSON.stringify(c.aliases ?? []),
        c.createdAt ?? new Date().toISOString(),
        c.updatedAt ?? new Date().toISOString(),
      ]
    );
  }
}

export async function migrateLegacyCategoriesTx(client: PoolClient): Promise<void> {
  await seedCategoriesTx(client);

  const videosRes = await client.query<{ id: string; category: string; sub_category: string | null; caption: string }>(
    'SELECT id, category, sub_category, caption FROM videos'
  );
  for (const row of videosRes.rows) {
    const mapped = mapLegacyItemCategory(row.category, row.sub_category ?? undefined, row.caption);
    if (mapped.migrated) {
      await client.query(
        'UPDATE videos SET category = $2, sub_category = COALESCE($3, sub_category), category_id = COALESCE($4, category_id) WHERE id = $1',
        [row.id, mapped.category, mapped.subCategory ?? null, mapped.categoryId ?? null]
      );
    }
  }

  const prodRes = await client.query<{ id: string; category: string; subcategory: string; name: string }>(
    'SELECT id, category, subcategory, name FROM products'
  );
  for (const row of prodRes.rows) {
    const mapped = mapLegacyItemCategory(row.category, row.subcategory, row.name);
    if (mapped.migrated) {
      await client.query(
        'UPDATE products SET category = $2, category_id = COALESCE($3, category_id) WHERE id = $1',
        [row.id, mapped.category, mapped.categoryId ?? null]
      );
    }
  }
}

export async function getCategoriesFromPg(): Promise<CategoryNode[]> {
  const res = await getPgPool().query(
    `SELECT id, parent_id, name, slug, sort_order, is_active, status,
            is_auto_created, visual_key, aliases, created_at, updated_at
     FROM categories
     ORDER BY parent_id NULLS FIRST, sort_order ASC, name ASC`
  );
  return res.rows.map((r) => ({
    id: String(r.id),
    parentId: r.parent_id ? String(r.parent_id) : null,
    name: String(r.name),
    slug: String(r.slug),
    sortOrder: Number(r.sort_order ?? 100),
    isActive: Boolean(r.is_active),
    status: (r.status as CategoryNode['status']) ?? 'active',
    source: (r.source as CategoryNode['source']) ?? (r.is_auto_created ? 'auto' : 'seed'),
    isAutoCreated: Boolean(r.is_auto_created),
    visualKey: r.visual_key ? String(r.visual_key) : undefined,
    aliases: Array.isArray(r.aliases) ? r.aliases : [],
    createdAt: r.created_at ? new Date(r.created_at).toISOString() : undefined,
    updatedAt: r.updated_at ? new Date(r.updated_at).toISOString() : undefined,
  }));
}

export async function upsertVideosTx(
  client: PoolClient,
  videos: ContentItem[]
): Promise<void> {
  for (const v of videos) {
    await client.query(
      `INSERT INTO videos (
        id, type, caption, creator_handle, published_at, posted_at, duration, duration_seconds,
        label, is_ad, sale_status, source, category, sub_category, category_id, subcategory_id,
        views, likes, comments, shares, engagement_rate,
        sales, estimated_gmv, product_id, image, visual_key, tiktok_url,
        auto_categorized, category_reason, category_source, shop_verified,
        validation_status, updated_at
      ) VALUES (
        $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,
        $17,$18,$19,$20,$21,$22,$23,$24,$25,$26,$27,$28,$29,$30,$31,$32,NOW()
      )
      ON CONFLICT (id) DO UPDATE SET
        type = EXCLUDED.type,
        caption = EXCLUDED.caption,
        creator_handle = EXCLUDED.creator_handle,
        published_at = EXCLUDED.published_at,
        posted_at = COALESCE(EXCLUDED.posted_at, videos.posted_at),
        duration = EXCLUDED.duration,
        duration_seconds = EXCLUDED.duration_seconds,
        label = EXCLUDED.label,
        is_ad = EXCLUDED.is_ad,
        sale_status = COALESCE(EXCLUDED.sale_status, videos.sale_status),
        source = EXCLUDED.source,
        category = EXCLUDED.category,
        sub_category = EXCLUDED.sub_category,
        category_id = EXCLUDED.category_id,
        subcategory_id = EXCLUDED.subcategory_id,
        views = EXCLUDED.views,
        likes = EXCLUDED.likes,
        comments = EXCLUDED.comments,
        shares = EXCLUDED.shares,
        engagement_rate = EXCLUDED.engagement_rate,
        sales = EXCLUDED.sales,
        estimated_gmv = EXCLUDED.estimated_gmv,
        product_id = EXCLUDED.product_id,
        image = COALESCE(EXCLUDED.image, videos.image),
        visual_key = EXCLUDED.visual_key,
        tiktok_url = EXCLUDED.tiktok_url,
        auto_categorized = EXCLUDED.auto_categorized,
        category_reason = EXCLUDED.category_reason,
        category_source = EXCLUDED.category_source,
        shop_verified = EXCLUDED.shop_verified,
        validation_status = EXCLUDED.validation_status,
        updated_at = NOW()`,
      [
        v.id,
        v.type,
        v.caption,
        v.creatorHandle,
        v.publishedAt,
        v.postedAt ?? null,
        v.duration,
        v.durationSeconds,
        v.label,
        Boolean(v.isAd ?? v.label === 'AD'),
        v.saleStatus ?? null,
        v.source,
        v.category,
        v.subCategory ?? null,
        v.categoryId ?? null,
        v.subcategoryId ?? null,
        v.views,
        v.likes,
        v.comments,
        v.shares,
        v.engagementRate,
        v.sales,
        v.estimatedGmv,
        v.productId,
        v.image ?? null,
        v.visualKey,
        v.tiktokUrl,
        Boolean(v.autoCategorized),
        v.categoryReason ?? null,
        v.categorySource ?? null,
        Boolean(v.shopVerified),
        v.validationStatus ?? 'manual',
      ]
    );
  }
}

export async function upsertProductsTx(
  client: PoolClient,
  products: ProductItem[]
): Promise<void> {
  for (const p of products) {
    await client.query(
      `INSERT INTO products (
        id, name, category, subcategory, sub_category, category_id, subcategory_id,
        shop_name, price, rating, commission,
        views, units_sold, estimated_gmv, sales_growth, conversion_rate,
        affiliate_creators, trending_rank, badge, description, tiktok_shop_url,
        image, visual_key, gallery, added_at, historical_data, creators,
        auto_categorized, category_reason, category_source, shop_verified,
        validation_status, updated_at
      ) VALUES (
        $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,
        $22,$23,$24::jsonb,$25,$26::jsonb,$27::jsonb,$28,$29,$30,$31,$32,NOW()
      )
      ON CONFLICT (id) DO UPDATE SET
        name = EXCLUDED.name,
        category = EXCLUDED.category,
        subcategory = EXCLUDED.subcategory,
        sub_category = EXCLUDED.sub_category,
        category_id = EXCLUDED.category_id,
        subcategory_id = EXCLUDED.subcategory_id,
        shop_name = EXCLUDED.shop_name,
        price = EXCLUDED.price,
        rating = EXCLUDED.rating,
        commission = EXCLUDED.commission,
        views = EXCLUDED.views,
        units_sold = EXCLUDED.units_sold,
        estimated_gmv = EXCLUDED.estimated_gmv,
        sales_growth = EXCLUDED.sales_growth,
        conversion_rate = EXCLUDED.conversion_rate,
        affiliate_creators = EXCLUDED.affiliate_creators,
        trending_rank = EXCLUDED.trending_rank,
        badge = EXCLUDED.badge,
        description = EXCLUDED.description,
        tiktok_shop_url = EXCLUDED.tiktok_shop_url,
        image = COALESCE(EXCLUDED.image, products.image),
        visual_key = EXCLUDED.visual_key,
        gallery = EXCLUDED.gallery,
        added_at = EXCLUDED.added_at,
        historical_data = EXCLUDED.historical_data,
        creators = EXCLUDED.creators,
        auto_categorized = EXCLUDED.auto_categorized,
        category_reason = EXCLUDED.category_reason,
        category_source = EXCLUDED.category_source,
        shop_verified = EXCLUDED.shop_verified,
        validation_status = EXCLUDED.validation_status,
        updated_at = NOW()`,
      [
        p.id,
        p.name,
        p.category,
        p.subcategory,
        p.subCategory ?? null,
        p.categoryId ?? null,
        p.subcategoryId ?? null,
        p.shopName,
        p.price,
        p.rating,
        p.commission,
        p.views,
        p.unitsSold,
        p.estimatedGmv,
        p.salesGrowth,
        p.conversionRate,
        p.affiliateCreators,
        p.trendingRank,
        p.badge,
        p.description,
        p.tiktokShopUrl,
        p.image ?? null,
        p.visualKey,
        JSON.stringify(p.gallery ?? []),
        p.addedAt,
        p.historicalData ? JSON.stringify(p.historicalData) : null,
        JSON.stringify(p.creators ?? []),
        Boolean(p.autoCategorized),
        p.categoryReason ?? null,
        p.categorySource ?? null,
        Boolean(p.shopVerified),
        p.validationStatus ?? 'manual',
      ]
    );
  }
}

export async function upsertKeywordsTx(
  client: PoolClient,
  keywords: KeywordItem[]
): Promise<void> {
  for (const k of keywords) {
    await client.query(
      `INSERT INTO keywords (
        id, product_id, keyword, category, sub_category, category_id, subcategory_id,
        market, periode, relevance,
        relevance_score, estimated_volume, growth, competition,
        related_content_count, demand_index, supply_index, keyword_gap_score,
        opportunity_score, trend, is_long_tail, related_keywords, suggested_angles,
        auto_categorized, category_reason, category_source, updated_at
      ) VALUES (
        $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,
        $20::jsonb,$21,$22::jsonb,$23::jsonb,$24,$25,$26,NOW()
      )
      ON CONFLICT (id) DO UPDATE SET
        product_id = EXCLUDED.product_id,
        keyword = EXCLUDED.keyword,
        category = EXCLUDED.category,
        sub_category = EXCLUDED.sub_category,
        category_id = EXCLUDED.category_id,
        subcategory_id = EXCLUDED.subcategory_id,
        market = EXCLUDED.market,
        periode = EXCLUDED.periode,
        relevance = EXCLUDED.relevance,
        relevance_score = EXCLUDED.relevance_score,
        estimated_volume = EXCLUDED.estimated_volume,
        growth = EXCLUDED.growth,
        competition = EXCLUDED.competition,
        related_content_count = EXCLUDED.related_content_count,
        demand_index = EXCLUDED.demand_index,
        supply_index = EXCLUDED.supply_index,
        keyword_gap_score = EXCLUDED.keyword_gap_score,
        opportunity_score = EXCLUDED.opportunity_score,
        trend = EXCLUDED.trend,
        is_long_tail = EXCLUDED.is_long_tail,
        related_keywords = EXCLUDED.related_keywords,
        suggested_angles = EXCLUDED.suggested_angles,
        auto_categorized = EXCLUDED.auto_categorized,
        category_reason = EXCLUDED.category_reason,
        category_source = EXCLUDED.category_source,
        updated_at = NOW()`,
      [
        k.id,
        k.productId,
        k.keyword,
        k.category ?? null,
        k.subCategory ?? null,
        k.categoryId ?? null,
        k.subcategoryId ?? null,
        k.market ?? null,
        k.periode ?? null,
        k.relevance,
        k.relevanceScore,
        k.estimatedVolume,
        k.growth,
        k.competition,
        k.relatedContentCount,
        k.demandIndex,
        k.supplyIndex,
        k.keywordGapScore,
        k.opportunityScore,
        k.trend ? JSON.stringify(k.trend) : null,
        k.isLongTail,
        JSON.stringify(k.relatedKeywords ?? []),
        JSON.stringify(k.suggestedAngles ?? []),
        Boolean(k.autoCategorized),
        k.categoryReason ?? null,
        k.categorySource ?? null,
      ]
    );
  }
}

export async function upsertProductViewTx(
  client: PoolClient,
  entries: ProductViewCatalogEntry[]
): Promise<void> {
  for (const pv of entries) {
    await client.query(
      `INSERT INTO product_view_records (
        product_id, campaign, custom_product_view, updated_at
      ) VALUES ($1, $2::jsonb, $3::jsonb, NOW())
      ON CONFLICT (product_id) DO UPDATE SET
        campaign = EXCLUDED.campaign,
        custom_product_view = COALESCE(EXCLUDED.custom_product_view, product_view_records.custom_product_view),
        updated_at = NOW()`,
      [
        pv.product_id,
        JSON.stringify(pv.campaign),
        pv.customProductView ? JSON.stringify(pv.customProductView) : null,
      ]
    );
  }
}

export async function upsertUsersTx(
  client: PoolClient,
  users: RegisteredUserInternal[]
): Promise<void> {
  for (const u of users) {
    await client.query(
      `INSERT INTO users (
        id, name, email, phone, secret_key_hash, secret_key_fingerprint,
        secret_key_masked, key_mode, auth_method, token_version, version,
        duration_days, created_at, updated_at, expires_at, status,
        last_login_at, note
      ) VALUES (
        $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18
      )
      ON CONFLICT (id) DO UPDATE SET
        name = EXCLUDED.name,
        email = EXCLUDED.email,
        phone = EXCLUDED.phone,
        secret_key_hash = EXCLUDED.secret_key_hash,
        secret_key_fingerprint = EXCLUDED.secret_key_fingerprint,
        secret_key_masked = EXCLUDED.secret_key_masked,
        key_mode = EXCLUDED.key_mode,
        auth_method = EXCLUDED.auth_method,
        token_version = EXCLUDED.token_version,
        version = EXCLUDED.version,
        duration_days = EXCLUDED.duration_days,
        updated_at = EXCLUDED.updated_at,
        expires_at = EXCLUDED.expires_at,
        status = EXCLUDED.status,
        last_login_at = EXCLUDED.last_login_at,
        note = EXCLUDED.note`,
      [
        u.id,
        u.name,
        u.email,
        u.phone,
        u.secretKeyHash ?? null,
        u.secretKeyFingerprint ?? null,
        u.secretKeyMasked ?? null,
        u.keyMode ?? 'auto',
        u.authMethod ?? 'secret_key',
        u.tokenVersion ?? 1,
        u.version ?? 1,
        u.durationDays,
        u.createdAt,
        u.updatedAt ?? u.createdAt,
        u.expiresAt,
        u.status,
        u.lastLoginAt ?? null,
        u.note ?? null,
      ]
    );
  }
}

export async function upsertMappingProfileTx(
  client: PoolClient,
  profile: MappingProfile
): Promise<void> {
  await client.query(
    `INSERT INTO mapping_profiles (
      profile_key, source_name, header_signature, section_hint, column_map, updated_at
    ) VALUES ($1,$2,$3,$4,$5::jsonb,$6)
    ON CONFLICT (profile_key) DO UPDATE SET
      source_name = EXCLUDED.source_name,
      header_signature = EXCLUDED.header_signature,
      section_hint = EXCLUDED.section_hint,
      column_map = EXCLUDED.column_map,
      updated_at = EXCLUDED.updated_at`,
    [
      profile.profileKey,
      profile.sourceName,
      profile.headerSignature,
      profile.sectionHint ?? null,
      JSON.stringify(profile.columnMap),
      profile.updatedAt,
    ]
  );
}

export async function insertImportHistoryTx(
  client: PoolClient,
  entry: ImportHistoryEntry
): Promise<void> {
  await client.query(
    `INSERT INTO import_history (
      id, batch_id, actor, source_name, total_rows, saved_count,
      new_count, updated_count, skipped_count, review_count, invalid_count,
      sync_version_after, status, sections_committed, created_at
    ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14::jsonb,$15)
    ON CONFLICT (id) DO NOTHING`,
    [
      entry.id,
      entry.batchId,
      entry.actor,
      entry.sourceName,
      entry.totalRows,
      entry.savedCount,
      entry.newCount,
      entry.updatedCount,
      entry.skippedCount,
      entry.reviewCount,
      entry.invalidCount,
      entry.syncVersionAfter,
      entry.status,
      entry.sectionsCommitted ? JSON.stringify(entry.sectionsCommitted) : null,
      entry.createdAt,
    ]
  );
}

export async function insertSyncLogsTx(
  client: PoolClient,
  logs: SyncLogEntry[]
): Promise<void> {
  for (const l of logs) {
    await client.query(
      `INSERT INTO sync_logs (
        id, section, action, summary, count, engine, actor, target_id, result, timestamp
      ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)
      ON CONFLICT (id) DO NOTHING`,
      [
        l.id,
        l.section,
        l.action,
        l.summary,
        l.count,
        l.engine,
        l.actor ?? null,
        l.targetId ?? null,
        l.result ?? null,
        l.timestamp,
      ]
    );
  }
}

export async function getPgRowCounts(): Promise<{
  categories: number;
  users: number;
  videos: number;
  products: number;
  keywords: number;
  productViewRecords: number;
  mappingProfiles: number;
  importHistory: number;
}> {
  const pool = getPgPool();
  const [cat, u, v, p, k, pv, mp, ih] = await Promise.all([
    pool.query('SELECT COUNT(*)::int AS cnt FROM categories'),
    pool.query('SELECT COUNT(*)::int AS cnt FROM users'),
    pool.query('SELECT COUNT(*)::int AS cnt FROM videos'),
    pool.query('SELECT COUNT(*)::int AS cnt FROM products'),
    pool.query('SELECT COUNT(*)::int AS cnt FROM keywords'),
    pool.query('SELECT COUNT(*)::int AS cnt FROM product_view_records'),
    pool.query('SELECT COUNT(*)::int AS cnt FROM mapping_profiles'),
    pool.query('SELECT COUNT(*)::int AS cnt FROM import_history'),
  ]);
  return {
    categories: Number(cat.rows[0]?.cnt ?? 0),
    users: Number(u.rows[0]?.cnt ?? 0),
    videos: Number(v.rows[0]?.cnt ?? 0),
    products: Number(p.rows[0]?.cnt ?? 0),
    keywords: Number(k.rows[0]?.cnt ?? 0),
    productViewRecords: Number(pv.rows[0]?.cnt ?? 0),
    mappingProfiles: Number(mp.rows[0]?.cnt ?? 0),
    importHistory: Number(ih.rows[0]?.cnt ?? 0),
  };
}

export async function notifyPgSync(payload: Record<string, unknown>): Promise<void> {
  if (!isPgConfigured()) return;
  try {
    await getPgPool().query('SELECT pg_notify($1, $2)', [
      'katalis_sync',
      JSON.stringify(payload),
    ]);
  } catch {
    // NOTIFY bersifat best-effort; SSE fallback polling tetap berjalan.
  }
}

export async function subscribePgSync(
  onEvent: (payload: Record<string, unknown>) => void
): Promise<() => void> {
  if (!isPgConfigured()) return () => {};
  const client = await getPgPool().connect();
  await client.query('LISTEN katalis_sync');
  const handler = (msg: { channel?: string; payload?: string }) => {
    if (msg.channel !== 'katalis_sync' || !msg.payload) return;
    try {
      onEvent(JSON.parse(msg.payload) as Record<string, unknown>);
    } catch {
      // ignore malformed notify
    }
  };
  client.on('notification', handler);
  return () => {
    try {
      client.query('UNLISTEN katalis_sync').catch(() => {});
    } catch {
      // ignore
    }
    client.off('notification', handler);
    client.release();
  };
}
