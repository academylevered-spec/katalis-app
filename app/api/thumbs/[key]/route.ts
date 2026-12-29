import { NextRequest, NextResponse } from 'next/server';
import { getThumbnailStorage } from '@/lib/thumbnails';

export const dynamic = 'force-dynamic';
export const runtime = 'nodejs';

const ALLOWED_EXT = new Set(['webp']);

export async function GET(
  _req: NextRequest,
  { params }: { params: Promise<{ key: string }> }
) {
  const { key } = await params;
  const safe = String(key);
  const ext = safe.split('.').pop()?.toLowerCase() ?? '';
  if (!ALLOWED_EXT.has(ext) || safe.includes('/') || safe.includes('..')) {
    return NextResponse.json({ error: 'Kunci thumbnail tidak valid.' }, { status: 400 });
  }

  const storage = getThumbnailStorage();
  const data = await storage.get(safe);
  if (!data) {
    return NextResponse.json({ error: 'Thumbnail tidak ditemukan.' }, { status: 404 });
  }

  return new NextResponse(new Uint8Array(data), {
    status: 200,
    headers: {
      'Content-Type': 'image/webp',
      'Content-Length': String(data.byteLength),
      'Cache-Control': 'public, max-age=31536000, immutable',
      'X-Content-Type-Options': 'nosniff',
    },
  });
}
