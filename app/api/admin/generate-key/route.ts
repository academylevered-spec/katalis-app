import { NextRequest, NextResponse } from 'next/server';
import { requireAdminRequest } from '@/lib/api-auth';
import { generateClientSecretKey } from '@/lib/auth';

export const dynamic = 'force-dynamic';

const NO_STORE_HEADERS = {
  'Cache-Control': 'no-store, no-cache, must-revalidate',
};

export async function POST(req: NextRequest) {
  const auth = requireAdminRequest(req);
  if (!auth.ok) return auth.response;

  // Never expose digests or derivation hashes in API responses
  const key = generateClientSecretKey();
  return NextResponse.json(
    {
      ok: true,
      key,
      algorithm: 'CSPRNG-160',
    },
    { headers: NO_STORE_HEADERS }
  );
}
