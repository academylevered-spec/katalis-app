import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { ensurePgHydrated } from '@/lib/store-async';
import {
  exportStagingProblemsCsv,
  getImportStagingView,
  patchImportStaging,
} from '@/lib/import-service';
import type {
  AdminCatalogSection,
  ImportRowStatus,
  ImportSectionChoice,
} from '@/lib/types';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

function parseFilterStatus(raw: string | null): ImportRowStatus | 'ALL' {
  if (
    raw === 'NEW' ||
    raw === 'UPDATE' ||
    raw === 'DUPLICATE' ||
    raw === 'REVIEW' ||
    raw === 'INVALID'
  ) {
    return raw;
  }
  return 'ALL';
}

export async function GET(
  req: NextRequest,
  context: { params: Promise<{ id: string }> }
) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;
  await ensurePgHydrated();

  const { id } = await context.params;
  const format = req.nextUrl.searchParams.get('format');

  if (format === 'csv-problems') {
    const exported = exportStagingProblemsCsv(id);
    if (!exported.ok) {
      return NextResponse.json(
        { ok: false, error: exported.error },
        { status: exported.status, headers: NO_STORE_HEADERS }
      );
    }
    return new NextResponse(exported.csv, {
      status: 200,
      headers: {
        ...NO_STORE_HEADERS,
        'Content-Type': 'text/csv; charset=utf-8',
        'Content-Disposition': `attachment; filename="${exported.fileName}"`,
        'X-Content-Type-Options': 'nosniff',
      },
    });
  }

  const filterStatus = parseFilterStatus(
    req.nextUrl.searchParams.get('filterStatus')
  );
  const search = req.nextUrl.searchParams.get('search') ?? '';
  const page = Number(req.nextUrl.searchParams.get('page') ?? 1) || 1;
  const pageSize = Number(req.nextUrl.searchParams.get('pageSize') ?? 50) || 50;

  const staging = getImportStagingView(id, {
    filterStatus,
    search,
    page,
    pageSize,
  });

  if (!staging) {
    return NextResponse.json(
      { ok: false, error: 'Sesi staging impor tidak ditemukan atau sudah kedaluwarsa.' },
      { status: 404, headers: NO_STORE_HEADERS }
    );
  }

  return NextResponse.json(
    { ok: true, staging },
    { headers: NO_STORE_HEADERS }
  );
}

export async function PATCH(
  req: NextRequest,
  context: { params: Promise<{ id: string }> }
) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;
  await ensurePgHydrated();

  const { id } = await context.params;
  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return NextResponse.json(
      { ok: false, error: 'Payload JSON tidak valid.' },
      { status: 400, headers: NO_STORE_HEADERS }
    );
  }

  const sectionOverride =
    body?.sectionOverride === 'auto' ||
    body?.sectionOverride === 'content' ||
    body?.sectionOverride === 'products' ||
    body?.sectionOverride === 'keywords' ||
    body?.sectionOverride === 'product-view'
      ? (body.sectionOverride as ImportSectionChoice)
      : undefined;

  const editCellsRaw = Array.isArray(body?.editCells)
    ? body.editCells
        .filter((e): e is Record<string, unknown> => Boolean(e && typeof e === 'object'))
        .map((e) => ({
          rowId: String(e.rowId ?? ''),
          cells:
            e.cells && typeof e.cells === 'object' && !Array.isArray(e.cells)
              ? (e.cells as Record<string, unknown>)
              : undefined,
          sectionOverride:
            e.sectionOverride === 'content' ||
            e.sectionOverride === 'products' ||
            e.sectionOverride === 'keywords' ||
            e.sectionOverride === 'product-view'
              ? (e.sectionOverride as AdminCatalogSection)
              : undefined,
          categoryOverride:
            typeof e.categoryOverride === 'string'
              ? e.categoryOverride
              : undefined,
          subCategoryOverride:
            typeof e.subCategoryOverride === 'string'
              ? e.subCategoryOverride
              : undefined,
        }))
        .filter((e) => Boolean(e.rowId))
    : undefined;

  const fixReviewRaw =
    body?.fixReviewCategory &&
    typeof body.fixReviewCategory === 'object' &&
    !Array.isArray(body.fixReviewCategory)
      ? {
          category: String(
            (body.fixReviewCategory as Record<string, unknown>).category ?? ''
          ),
          subCategory:
            typeof (body.fixReviewCategory as Record<string, unknown>).subCategory === 'string'
              ? String((body.fixReviewCategory as Record<string, unknown>).subCategory)
              : undefined,
          rowIds: Array.isArray(
            (body.fixReviewCategory as Record<string, unknown>).rowIds
          )
            ? (
                (body.fixReviewCategory as Record<string, unknown>)
                  .rowIds as unknown[]
              ).map((x) => String(x))
            : undefined,
        }
      : undefined;

  const result = patchImportStaging(id, {
    expectedRevision:
      typeof body?.expectedRevision === 'number'
        ? body.expectedRevision
        : undefined,
    columnMap:
      body?.columnMap &&
      typeof body.columnMap === 'object' &&
      !Array.isArray(body.columnMap)
        ? (body.columnMap as Record<string, string>)
        : undefined,
    confirmMapping:
      typeof body?.confirmMapping === 'boolean'
        ? body.confirmMapping
        : undefined,
    sectionOverride,
    batchCategory:
      typeof body?.batchCategory === 'string' ? body.batchCategory : undefined,
    batchSubCategory:
      typeof body?.batchSubCategory === 'string'
        ? body.batchSubCategory
        : undefined,
    editCells: editCellsRaw,
    fixReviewCategory: fixReviewRaw,
    selectAllValidUpdates:
      typeof body?.selectAllValidUpdates === 'boolean'
        ? body.selectAllValidUpdates
        : undefined,
    selectedRowIds:
      body?.selectedRowIds &&
      typeof body.selectedRowIds === 'object' &&
      !Array.isArray(body.selectedRowIds)
        ? (body.selectedRowIds as Record<string, boolean>)
        : undefined,
  });

  if (!result.ok) {
    return NextResponse.json(
      { ok: false, error: result.error },
      { status: result.status, headers: NO_STORE_HEADERS }
    );
  }

  return NextResponse.json(
    { ok: true, staging: result.staging },
    { headers: NO_STORE_HEADERS }
  );
}
