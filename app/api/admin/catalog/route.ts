import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { validateCatalogJsonFallback } from '@/lib/admin-schemas';
import {
  deleteCatalogItemAsync,
  scheduleThumbnailEnrichmentAsync,
  upsertCatalogItemsAsync,
} from '@/lib/store-async';
import type { AdminCatalogSection } from '@/lib/types';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

const VALID_SECTIONS: AdminCatalogSection[] = [
  'content',
  'products',
  'keywords',
  'product-view',
];

function isValidSection(val: unknown): val is AdminCatalogSection {
  return (
    typeof val === 'string' &&
    VALID_SECTIONS.includes(val as AdminCatalogSection)
  );
}

export async function POST(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const section = body?.section;
  if (!isValidSection(section)) {
    return NextResponse.json(
      { ok: false, error: 'Section katalog tidak valid.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const rawJson =
    typeof body?.rawJson === 'string'
      ? body.rawJson
      : body?.item !== undefined
      ? JSON.stringify(body.item)
      : '';

  if (!rawJson.trim()) {
    return NextResponse.json(
      { ok: false, error: 'Data JSON, URL, atau item input kosong.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  if (Buffer.byteLength(rawJson, 'utf8') > 2_000_000) {
    return NextResponse.json(
      { ok: false, error: 'Ukuran input melebihi batas 2MB.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const dryRun = Boolean(body?.dryRun);

  const validation = validateCatalogJsonFallback(section, rawJson);
  if (!validation.ok || validation.items.length === 0) {
    return NextResponse.json(
      {
        ok: false,
        error:
          validation.errors[0] ||
          'Input gagal melewati validasi skema katalog.',
        errors: validation.errors,
        engine: validation.engine,
      },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  if (dryRun) {
    return NextResponse.json(
      {
        ok: true,
        dryRun: true,
        count: validation.items.length,
        engine: validation.engine,
        stats: validation.stats,
        warnings: validation.errors,
        items: validation.items,
      },
      { headers: NO_STORE_HEADERS }
    );
  }

  const action = typeof body?.rawJson === 'string' ? 'json-import' : 'create';
  const saved = await upsertCatalogItemsAsync(
    section,
    validation.items,
    validation.engine,
    action
  );

  // Pipeline thumbnail otomatis (unduh → proses sharp → simpan → SSE) berjalan
  // di latar belakang untuk item konten/produk yang baru.
  if (section === 'content' || section === 'products') {
    scheduleThumbnailEnrichmentAsync();
  }

  return NextResponse.json(
    {
      ok: true,
      dryRun: false,
      syncVersion: saved.syncVersion,
      count: saved.count,
      engine: validation.engine,
      stats: validation.stats,
      warnings: validation.errors,
      items: validation.items,
      thumbScheduled:
        (section === 'content' || section === 'products') && saved.thumbPending > 0,
    },
    { headers: NO_STORE_HEADERS }
  );
}

export async function DELETE(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const section = body?.section;
  const id = typeof body?.id === 'string' ? body.id.trim() : '';

  if (!isValidSection(section) || !id) {
    return NextResponse.json(
      { ok: false, error: 'Section dan ID item wajib diisi.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const removed = await deleteCatalogItemAsync(section, id);
  if (!removed) {
    return NextResponse.json(
      { ok: false, error: 'Item tidak ditemukan di katalog.' },
      { status: 404, headers: NO_STORE_HEADERS }
    );
  }

  return NextResponse.json({ ok: true }, { headers: NO_STORE_HEADERS });
}
