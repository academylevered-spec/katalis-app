import { NextResponse } from 'next/server';
import {
  extractBearerToken,
  verifySessionToken,
  type SessionTokenPayload,
} from './auth';
import {
  validateActiveAdminSession,
  validateActiveMemberSession,
} from './server-store';
import type { SessionUser } from './types';

export type RequestAuthResult =
  | { ok: true; session: SessionUser; tokenPayload: SessionTokenPayload }
  | { ok: false; response: NextResponse };

export function authenticateRequest(req: Request): RequestAuthResult {
  const token = extractBearerToken(req);
  if (!token) {
    return {
      ok: false,
      response: NextResponse.json(
        { ok: false, error: 'Sesi login diperlukan. Silakan masuk terlebih dahulu.' },
        { status: 401 }
      ),
    };
  }

  const decoded = verifySessionToken(token);
  if (!decoded) {
    return {
      ok: false,
      response: NextResponse.json(
        { ok: false, error: 'Token sesi tidak valid atau sudah kedaluwarsa.' },
        { status: 401 }
      ),
    };
  }

  if (decoded.role === 'admin') {
    const adminCheck = validateActiveAdminSession(decoded.tv);
    if (!adminCheck.valid) {
      return {
        ok: false,
        response: NextResponse.json(
          { ok: false, error: adminCheck.reason, code: 'ADMIN_SESSION_REVOKED' },
          { status: 401 }
        ),
      };
    }
    return {
      ok: true,
      tokenPayload: decoded,
      session: {
        id: 'admin',
        role: 'admin',
        name: 'Administrator',
        identifier: 'Admin Secret Key',
        expiresAt: null,
        remainingDays: null,
      },
    };
  }

  const memberCheck = validateActiveMemberSession(decoded.sub, decoded.tv);
  if (!memberCheck.valid) {
    const status = memberCheck.code === 'TOKEN_VERSION_MISMATCH' ? 401 : 403;
    return {
      ok: false,
      response: NextResponse.json(
        {
          ok: false,
          error: memberCheck.reason,
          code: memberCheck.code ?? 'ACCESS_EXPIRED_OR_REVOKED',
        },
        { status }
      ),
    };
  }

  const u = memberCheck.user;
  return {
    ok: true,
    tokenPayload: decoded,
    session: {
      id: u.id,
      role: 'member',
      name: u.name,
      identifier: u.email || u.phone || u.secretKeyMasked || u.name,
      expiresAt: u.expiresAt,
      remainingDays: u.remainingDays,
    },
  };
}

export function requireAdminRequest(req: Request): RequestAuthResult {
  const auth = authenticateRequest(req);
  if (!auth.ok) return auth;
  if (auth.session.role !== 'admin') {
    return {
      ok: false,
      response: NextResponse.json(
        { ok: false, error: 'Akses khusus Administrator diperlukan.' },
        { status: 403 }
      ),
    };
  }
  return auth;
}

export async function authenticateRequestAsync(req: Request): Promise<RequestAuthResult> {
  const token = extractBearerToken(req);
  if (!token) {
    return {
      ok: false,
      response: NextResponse.json(
        { ok: false, error: 'Sesi login diperlukan. Silakan masuk terlebih dahulu.' },
        { status: 401 }
      ),
    };
  }

  const decoded = verifySessionToken(token);
  if (!decoded) {
    return {
      ok: false,
      response: NextResponse.json(
        { ok: false, error: 'Token sesi tidak valid atau sudah kedaluwarsa.' },
        { status: 401 }
      ),
    };
  }

  const { validateActiveAdminSessionAsync, validateActiveMemberSessionAsync } = await import(
    './store-async'
  );

  if (decoded.role === 'admin') {
    const adminCheck = await validateActiveAdminSessionAsync(decoded.tv);
    if (!adminCheck.valid) {
      return {
        ok: false,
        response: NextResponse.json(
          { ok: false, error: adminCheck.reason, code: 'ADMIN_SESSION_REVOKED' },
          { status: 401 }
        ),
      };
    }
    return {
      ok: true,
      tokenPayload: decoded,
      session: {
        id: 'admin',
        role: 'admin',
        name: 'Administrator',
        identifier: 'Admin Secret Key',
        expiresAt: null,
        remainingDays: null,
      },
    };
  }

  const memberCheck = await validateActiveMemberSessionAsync(decoded.sub, decoded.tv);
  if (!memberCheck.valid) {
    const status = memberCheck.code === 'TOKEN_VERSION_MISMATCH' ? 401 : 403;
    return {
      ok: false,
      response: NextResponse.json(
        {
          ok: false,
          error: memberCheck.reason,
          code: memberCheck.code ?? 'ACCESS_EXPIRED_OR_REVOKED',
        },
        { status }
      ),
    };
  }

  const u = memberCheck.user;
  return {
    ok: true,
    tokenPayload: decoded,
    session: {
      id: u.id,
      role: 'member',
      name: u.name,
      identifier: u.email || u.phone || u.secretKeyMasked || u.name,
      expiresAt: u.expiresAt,
      remainingDays: u.remainingDays,
    },
  };
}

export async function requireAdminRequestAsync(req: Request): Promise<RequestAuthResult> {
  const auth = await authenticateRequestAsync(req);
  if (!auth.ok) return auth;
  if (auth.session.role !== 'admin') {
    return {
      ok: false,
      response: NextResponse.json(
        { ok: false, error: 'Akses khusus Administrator diperlukan.' },
        { status: 403 }
      ),
    };
  }
  return auth;
}
