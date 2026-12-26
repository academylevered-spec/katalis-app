import { NextRequest, NextResponse } from 'next/server';
import { authenticateRequestAsync } from '@/lib/api-auth';
import { fetchProductViewLive } from '@/lib/product-fetcher';
import { parseProductInput } from '@/lib/product-view-service';
import { buildFallbackProductViewData } from '@/lib/server-store';
import {
  getProductViewLookupAsync,
  saveProductViewEntryFromLiveAsync,
} from '@/lib/store-async';

export const dynamic = 'force-dynamic';

export async function POST(req: NextRequest) {
  const auth = await authenticateRequestAsync(req);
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
  const lookup = parsedInput.productId
    ? await getProductViewLookupAsync(parsedInput.productId)
    : { direct: null, adminView: null };

  // Data yang diinput Admin langsung tampil, tanpa menunggu fetch marketplace.
  if (lookup.adminView) {
    return NextResponse.json({ ok: true, ...lookup.adminView });
  }

  const result = await fetchProductViewLive(query);
  if (!result.ok) {
    if (lookup.direct) {
      return NextResponse.json({
        ok: true,
        data: buildFallbackProductViewData(lookup.direct),
        campaignInsight: lookup.direct.campaign,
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

  // Simpan hasil fetch live ke PostgreSQL/store agar tampilan berikutnya instan dan
  // data tetap tersedia saat marketplace memicu security check.
  await saveProductViewEntryFromLiveAsync(result.data).catch(() => {});

  const storedLookup = await getProductViewLookupAsync(result.data.productId);
  const campaignInsight = storedLookup.direct?.campaign ?? null;

  return NextResponse.json({
    ok: true,
    data: result.data,
    campaignInsight,
  });
}
