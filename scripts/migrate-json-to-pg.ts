import fs from 'node:fs';
import path from 'node:path';
import {
  ensurePgSchema,
  getPgPool,
  getPgRowCounts,
  insertImportHistoryTx,
  insertSyncLogsTx,
  isPgConfigured,
  seedCategoriesTx,
  upsertCategoriesTx,
  upsertKeywordsTx,
  upsertMappingProfileTx,
  upsertProductsTx,
  upsertProductViewTx,
  upsertUsersTx,
  upsertVideosTx,
  withPgTransaction,
} from '../lib/pg-store';
import { buildSeedCategoryNodes } from '../lib/categories';
import type { PersistedStoreState } from '../lib/server-store';

interface CliOptions {
  dryRun: boolean;
  backup: boolean;
  rollback: boolean;
  jsonPath: string;
}

function parseCliArgs(argv: string[]): CliOptions {
  const defaultJson = path.resolve(process.cwd(), '.data', 'katalis-store.json');
  let jsonPath = defaultJson;
  let dryRun = false;
  let backup = false;
  let rollback = false;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--dry-run') dryRun = true;
    else if (arg === '--backup') backup = true;
    else if (arg === '--rollback') rollback = true;
    else if (arg === '--json' && argv[i + 1]) {
      jsonPath = path.resolve(process.cwd(), argv[i + 1]);
      i += 1;
    }
  }
  return { dryRun, backup, rollback, jsonPath };
}

export async function runMigrationCli(argv: string[]): Promise<{
  ok: boolean;
  dryRun: boolean;
  sourceCounts: Record<string, number>;
  pgCounts?: Record<string, number>;
  backupPath?: string;
  message: string;
}> {
  const opts = parseCliArgs(argv);

  if (!fs.existsSync(opts.jsonPath)) {
    return {
      ok: false,
      dryRun: opts.dryRun,
      sourceCounts: {},
      message: `File JSON sumber tidak ditemukan: ${opts.jsonPath}`,
    };
  }

  const raw = fs.readFileSync(opts.jsonPath, 'utf8');
  const parsed = JSON.parse(raw) as Partial<PersistedStoreState>;
  const state: PersistedStoreState = {
    adminCredentialHash: parsed.adminCredentialHash ?? null,
    adminTokenVersion: parsed.adminTokenVersion ?? 1,
    categories:
      Array.isArray(parsed.categories) && parsed.categories.length > 0
        ? parsed.categories
        : buildSeedCategoryNodes(),
    users: Array.isArray(parsed.users) ? parsed.users : [],
    videos: Array.isArray(parsed.videos) ? parsed.videos : [],
    products: Array.isArray(parsed.products) ? parsed.products : [],
    keywords: Array.isArray(parsed.keywords) ? parsed.keywords : [],
    productViewRecords:
      parsed.productViewRecords && typeof parsed.productViewRecords === 'object'
        ? parsed.productViewRecords
        : {},
    syncLogs: Array.isArray(parsed.syncLogs) ? parsed.syncLogs : [],
    mappingProfiles:
      parsed.mappingProfiles && typeof parsed.mappingProfiles === 'object'
        ? parsed.mappingProfiles
        : {},
    importHistory: Array.isArray(parsed.importHistory)
      ? parsed.importHistory
      : [],
    idempotencyRecords:
      parsed.idempotencyRecords && typeof parsed.idempotencyRecords === 'object'
        ? parsed.idempotencyRecords
        : {},
    productRequests: Array.isArray(parsed.productRequests)
      ? parsed.productRequests
      : [],
    settings: {
      dailyProductRequestLimit:
        typeof parsed.settings?.dailyProductRequestLimit === 'number' &&
        parsed.settings.dailyProductRequestLimit > 0
          ? parsed.settings.dailyProductRequestLimit
          : 10,
    },
    syncVersion: typeof parsed.syncVersion === 'number' ? parsed.syncVersion : 1,
    updatedAt: parsed.updatedAt ?? new Date().toISOString(),
  };

  const sourceCounts = {
    categories: state.categories.length,
    users: state.users.length,
    videos: state.videos.length,
    products: state.products.length,
    keywords: state.keywords.length,
    productViewRecords: Object.keys(state.productViewRecords).length,
    mappingProfiles: Object.keys(state.mappingProfiles).length,
    importHistory: state.importHistory.length,
  };

  let backupPath: string | undefined;
  if (opts.backup && !opts.dryRun) {
    backupPath = `${opts.jsonPath}.bak.${Date.now()}`;
    fs.copyFileSync(opts.jsonPath, backupPath);
  }

  if (opts.dryRun) {
    return {
      ok: true,
      dryRun: true,
      sourceCounts,
      message: `Dry-run migrasi siap: ${sourceCounts.users} klien, ${sourceCounts.videos} konten, ${sourceCounts.products} produk, ${sourceCounts.keywords} keyword, ${sourceCounts.productViewRecords} product-view.`,
    };
  }

  if (!isPgConfigured()) {
    return {
      ok: false,
      dryRun: false,
      sourceCounts,
      backupPath,
      message: 'DATABASE_URL belum diatur. Gunakan --dry-run atau atur DATABASE_URL terlebih dahulu.',
    };
  }

  if (opts.rollback) {
    await ensurePgSchema();
    await withPgTransaction(async (client) => {
      await client.query(
        'TRUNCATE TABLE users, videos, products, keywords, product_view_records, mapping_profiles, import_history, sync_logs, idempotency_records'
      );
    });
    return {
      ok: true,
      dryRun: false,
      sourceCounts,
      backupPath,
      message: 'Rollback selesai: tabel PostgreSQL telah dibersihkan.',
    };
  }

  await ensurePgSchema();
  await withPgTransaction(async (client) => {
    await client.query(
      `INSERT INTO store_meta (id, admin_credential_hash, admin_token_version, sync_version, updated_at)
       VALUES (1, $1, $2, $3, $4)
       ON CONFLICT (id) DO UPDATE SET
         admin_credential_hash = COALESCE(EXCLUDED.admin_credential_hash, store_meta.admin_credential_hash),
         admin_token_version = GREATEST(store_meta.admin_token_version, EXCLUDED.admin_token_version),
         sync_version = GREATEST(store_meta.sync_version, EXCLUDED.sync_version),
         updated_at = NOW()`,
      [
        state.adminCredentialHash,
        state.adminTokenVersion,
        state.syncVersion,
        state.updatedAt,
      ]
    );

    await seedCategoriesTx(client);
    await upsertCategoriesTx(client, state.categories);
    await upsertUsersTx(client, state.users);
    await upsertVideosTx(client, state.videos);
    await upsertProductsTx(client, state.products);
    await upsertKeywordsTx(client, state.keywords);
    await upsertProductViewTx(client, Object.values(state.productViewRecords));

    for (const profile of Object.values(state.mappingProfiles)) {
      await upsertMappingProfileTx(client, profile);
    }
    for (const h of state.importHistory) {
      await insertImportHistoryTx(client, h);
    }
    await insertSyncLogsTx(client, state.syncLogs);

    for (const [k, rec] of Object.entries(state.idempotencyRecords)) {
      await client.query(
        `INSERT INTO idempotency_records (key, action, resource_id, status, created_at)
         VALUES ($1,$2,$3,$4,$5) ON CONFLICT (key) DO NOTHING`,
        [k, rec.action, rec.resourceId, rec.status, rec.createdAt]
      );
    }
  });

  const pgCounts = await getPgRowCounts();
  return {
    ok: true,
    dryRun: false,
    sourceCounts,
    pgCounts,
    backupPath,
    message: 'Migrasi JSON ke PostgreSQL selesai dan jumlah baris diverifikasi.',
  };
}

const isDirectMain =
  typeof process !== 'undefined' &&
  process.argv[1]?.includes('migrate-json-to-pg');

if (isDirectMain) {
  runMigrationCli(process.argv.slice(2))
    .then(async (res) => {
      console.log(JSON.stringify(res, null, 2));
      if (isPgConfigured()) {
        await getPgPool().end().catch(() => {});
      }
      process.exit(res.ok ? 0 : 1);
    })
    .catch((err) => {
      console.error(err instanceof Error ? err.message : String(err));
      process.exit(1);
    });
}
