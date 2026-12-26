import { NextRequest, NextResponse } from 'next/server';
import { authenticateRequest } from '@/lib/api-auth';
import { fetchProductViewLive } from '@/lib/product-fetcher';
import { parseProductInput } from '@/lib/product-view-service';
import {
  buildFallbackProductViewData,
  getAdminProductView,
  getProductViewEntry,
  saveProductViewEntryFromLive,
} from '@/lib/server-store';

export const dynamic = 'force-dynamic';

export async function POST(req: NextRequest) {
  const auth = authenticateRequest(req);
  if (!auth.ok) return auth.response;

  let body: unknown;
  try {
    body = await req.json();
  } catch {
    return NextResponse.json(
      {
        ok: false,
        code: 'INVALID_INPUT',
        error: 'Payload JSON tidak valid.',
      },
      { status: 400 }
    );
  }

  const query =
    body && typeof body === 'object' && 'query' in body
      ? (body as { query?: unknown }).query
      : '';

  if (typeof query !== 'string' || !query.trim()) {
    return NextResponse.json(
      {
        ok: false,
        code: 'INVALID_INPUT',
        error: 'Masukkan Product ID atau URL produk TikTok Shop.',
      },
      { status: 400 }
    );
  }

  if (query.length > 1200) {
    return NextResponse.json(
      {
        ok: false,
        code: 'INVALID_INPUT',
        error: 'Input terlalu panjang.',
      },
      { status: 400 }
    );
  }

  const parsedInput = parseProductInput(query);
  const directStoredEntry = parsedInput.productId
    ? getProductViewEntry(parsedInput.productId)
    : null;

  // Data yang diinput Admin langsung tampil, tanpa menunggu fetch marketplace.
  const adminView = parsedInput.productId ? getAdminProductView(parsedInput.productId) : null;
  if (adminView) {
    return NextResponse.json({ ok: true, ...adminView });
  }

  const result = await fetchProductViewLive(query);
  if (!result.ok) {
    if (directStoredEntry) {
      return NextResponse.json({
        ok: true,
        data: buildFallbackProductViewData(directStoredEntry),
        campaignInsight: directStoredEntry.campaign,
      });
    }
    return NextResponse.json(
      {
        ok: false,
        code: result.code,
        error: result.error,
      },
      { status: result.status }
    );
  }

  // Simpan hasil fetch live ke katalog agar tampilan berikutnya instan dan
  // data tetap tersedia saat marketplace memicu security check. Tidak fatal.
  saveProductViewEntryFromLive(result.data);

  const storedEntry = getProductViewEntry(result.data.productId);
  const campaignInsight = storedEntry?.campaign ?? null;

  return NextResponse.json({
    ok: true,
    data: result.data,
    campaignInsight,
  });
}
