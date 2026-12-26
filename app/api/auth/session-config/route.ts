import { NextResponse } from 'next/server';
import { needsAdminSetup } from '@/lib/server-store';

export const dynamic = 'force-dynamic';

export async function GET() {
  const status = needsAdminSetup();
  return NextResponse.json({
    ok: true,
    ...status,
  });
}
