import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequestAsync } from '@/lib/api-auth';
import { getStoreState } from '@/lib/server-store';
import {
  enrichOEmbedThumbnailAsync,
  enrichPendingThumbnailsAsync,
  enrichProductThumbnailFromUrlAsync,
  enrichThumbnailFromUrlAsync,
  ensurePgHydrated,
  updateProductThumbnailAsync,
  updateVideoThumbnailAsync,
} from '@/lib/store-async';
import {
  extractVideoIdFromFilename,
  fetchAndStoreThumbnail,
  getThumbnailStorageWarning,
} from '@/lib/thumbnails';

export const dynamic = 'force-dynamic';
export const runtime = 'nodejs';

const NO_STORE = { 'Cache-Control': 'no-store' };

function jsonError(error: string, status = 400) {
  return NextResponse.json({ ok: false, error }, { status, headers: NO_STORE });
}

export async function GET(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;

  await ensurePgHydrated();
  const { searchParams } = new URL(req.url);
  const filter = searchParams.get('filter') ?? 'all';
  const state = getStoreState();
  let videos = state.videos;
  if (filter === 'missing') {
    videos = videos.filter(
      (v) => !v.thumbnailStatus || v.thumbnailStatus === 'missing' || v.thumbnailStatus === 'failed'
    );
  } else if (filter === 'pending') {
    videos = videos.filter((v) => v.thumbnailStatus === 'pending');
  }
  let products = state.products;
  if (filter === 'missing') {
    products = products.filter(
      (p) => !p.thumbnailStatus || p.thumbnailStatus === 'missing' || p.thumbnailStatus === 'failed'
    );
  } else if (filter === 'pending') {
    products = products.filter((p) => p.thumbnailStatus === 'pending');
  }

  return NextResponse.json(
    {
      ok: true,
      warning: getThumbnailStorageWarning(),
      counts: {
        all: state.videos.length,
        ready: state.videos.filter((v) => v.thumbnailStatus === 'ready').length,
        pending: state.videos.filter((v) => v.thumbnailStatus === 'pending').length,
        missing: state.videos.filter(
          (v) => !v.thumbnailStatus || v.thumbnailStatus === 'missing' || v.thumbnailStatus === 'failed'
        ).length,
      },
      productCounts: {
        all: state.products.length,
        ready: state.products.filter((p) => p.thumbnailStatus === 'ready').length,
        pending: state.products.filter((p) => p.thumbnailStatus === 'pending').length,
        missing: state.products.filter(
          (p) => !p.thumbnailStatus || p.thumbnailStatus === 'missing' || p.thumbnailStatus === 'failed'
        ).length,
      },
      videos: videos.slice(0, 300).map((v) => ({
        id: v.id,
        caption: v.caption,
        thumbnailStatus: v.thumbnailStatus,
        thumbnailSource: v.thumbnailSource,
        thumbnailKey: v.thumbnailKey,
        image: v.image,
      })),
      products: products.slice(0, 300).map((p) => ({
        id: p.id,
        caption: p.name,
        thumbnailStatus: p.thumbnailStatus,
        thumbnailSource: p.thumbnailSource,
        thumbnailKey: p.thumbnailKey,
        image: p.image,
      })),
    },
    { headers: NO_STORE }
  );
}

export async function POST(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;
  await ensurePgHydrated();

  const contentType = req.headers.get('content-type') ?? '';
  try {
    if (contentType.includes('multipart/form-data')) {
      const form = await req.formData();
      const action = String(form.get('action') ?? 'upload');
      if (action === 'retry') {
        const result = await enrichPendingThumbnailsAsync({ limit: 24 });
        return NextResponse.json(
          { ...result, ok: true, warning: getThumbnailStorageWarning() },
          { headers: NO_STORE }
        );
      }

      const files = form.getAll('files').filter((f): f is File => f instanceof File);
      const single = form.get('file');
      if (single instanceof File) files.push(single);
      const videoId = String(form.get('videoId') ?? '').trim();
      const remoteUrl = String(form.get('url') ?? '').trim();

      if (remoteUrl) {
        const targetId = videoId || extractVideoIdFromFilename(remoteUrl);
        if (!targetId) return jsonError('videoId wajib diisi untuk sumber URL.');
        const ok = await enrichThumbnailFromUrlAsync(targetId, remoteUrl, 'url');
        return NextResponse.json(
          { ok, videoId: targetId, warning: getThumbnailStorageWarning() },
          { headers: NO_STORE }
        );
      }

      if (action === 'oembed') {
        if (!videoId) return jsonError('videoId wajib diisi.');
        const ok = await enrichOEmbedThumbnailAsync(videoId);
        return NextResponse.json(
          { ok, videoId, warning: getThumbnailStorageWarning() },
          { headers: NO_STORE }
        );
      }

      if (files.length === 0) return jsonError('Tidak ada file gambar yang diunggah.');
      const results: Array<{ file: string; videoId: string; ok: boolean; error?: string }> = [];
      for (const file of files.slice(0, 30)) {
        const targetId = videoId || extractVideoIdFromFilename(file.name);
        if (!targetId) {
          results.push({ file: file.name, videoId: '', ok: false, error: 'Nama file tanpa video_id.' });
          continue;
        }
        try {
          const buffer = Buffer.from(await file.arrayBuffer());
          if (buffer.byteLength > 5 * 1024 * 1024) {
            throw new Error('Ukuran file melebihi 5 MB.');
          }
          const stored = await fetchAndStoreThumbnailFromBuffer(buffer);
          await updateVideoThumbnailAsync(targetId, {
            key: stored.key,
            status: 'ok',
            source: 'upload',
          });
          results.push({ file: file.name, videoId: targetId, ok: true });
        } catch (err) {
          results.push({
            file: file.name,
            videoId: targetId,
            ok: false,
            error: err instanceof Error ? err.message : 'Gagal memproses gambar.',
          });
        }
      }
      return NextResponse.json(
        { ok: results.every((r) => r.ok), results, warning: getThumbnailStorageWarning() },
        { headers: NO_STORE }
      );
    }

    const body = (await req.json()) as Record<string, unknown>;
    const action = String(body.action ?? '');
    if (action === 'retry') {
      const result = await enrichPendingThumbnailsAsync({ limit: 24 });
      return NextResponse.json(
        { ...result, ok: true, warning: getThumbnailStorageWarning() },
        { headers: NO_STORE }
      );
    }
    if (action === 'oembed') {
      const videoId = String(body.videoId ?? '').trim();
      if (!videoId) return jsonError('videoId wajib diisi.');
      const ok = await enrichOEmbedThumbnailAsync(videoId);
      return NextResponse.json({ ok, videoId }, { headers: NO_STORE });
    }
    if (action === 'replace' || action === 'url') {
      const videoId = String(body.videoId ?? '').trim();
      const productId = String(body.productId ?? '').trim();
      const url = String(body.url ?? '').trim();
      if ((!videoId && !productId) || !url) {
        return jsonError('videoId/productId dan url wajib diisi.');
      }
      if (productId) {
        const ok = await enrichProductThumbnailFromUrlAsync(productId, url);
        return NextResponse.json({ ok, productId }, { headers: NO_STORE });
      }
      const ok = await enrichThumbnailFromUrlAsync(videoId, url, 'url');
      return NextResponse.json({ ok, videoId }, { headers: NO_STORE });
    }
    return jsonError('Aksi thumbnail tidak dikenal.');
  } catch (err) {
    return jsonError(
      err instanceof Error ? err.message : 'Gagal memproses thumbnail.',
      400
    );
  }
}

async function fetchAndStoreThumbnailFromBuffer(buffer: Buffer) {
  const { storeThumbnailBuffer } = await import('@/lib/thumbnails');
  return storeThumbnailBuffer(buffer);
}

export async function DELETE(req: NextRequest) {
  const auth = await requireAdminRequestAsync(req);
  if (!auth.ok) return auth.response;
  let body: Record<string, unknown> | null = null;
  try {
    body = (await req.json()) as Record<string, unknown>;
  } catch {
    return jsonError('Payload JSON tidak valid.');
  }
  const videoId = String(body?.videoId ?? '').trim();
  const productId = String(body?.productId ?? '').trim();
  if (videoId) {
    await updateVideoThumbnailAsync(videoId, { status: 'missing' });
    return NextResponse.json({ ok: true }, { headers: NO_STORE });
  }
  if (productId) {
    await updateProductThumbnailAsync(productId, { status: 'missing' });
    return NextResponse.json({ ok: true }, { headers: NO_STORE });
  }
  return jsonError('videoId atau productId wajib diisi.');
}
