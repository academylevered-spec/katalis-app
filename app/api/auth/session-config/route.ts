import { NextResponse } from 'next/server';
import { needsAdminSetupAsync } from '@/lib/store-async';

export const dynamic = 'force-dynamic';

export async function GET() {
  const status = await needsAdminSetupAsync();
  return NextResponse.json({
    ok: true,
    ...status,
  });
}
