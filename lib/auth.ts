import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import type { PublicUserRecord, RegisteredUserInternal, UserRole } from './types';

export interface SessionTokenPayload {
  sub: string;
  role: UserRole;
  tv: number;
  iat: number;
  exp: number;
}

const DEFAULT_KEY_DIR = path.resolve(process.cwd(), '.data');
const DEFAULT_KEY_FILE = path.join(DEFAULT_KEY_DIR, '.signing-key');

declare global {
  var __katalisSigningSecret: string | undefined;
}

export function getSigningSecret(keyFilePath = DEFAULT_KEY_FILE): string {
  const isProduction =
    process.env.NODE_ENV === 'production' &&
    process.env.NEXT_PHASE !== 'phase-production-build';
  const envSecret = process.env.SESSION_SIGNING_SECRET?.trim();
  if (envSecret && envSecret.length >= 32) {
    return envSecret;
  }

  if (isProduction) {
    if (envSecret && envSecret.length > 0 && envSecret.length < 32) {
      throw new Error(
        'SESSION_SIGNING_SECRET minimal harus 32 karakter di lingkungan produksi.'
      );
    }
    try {
      if (fs.existsSync(keyFilePath)) {
        const existing = fs.readFileSync(keyFilePath, 'utf8').trim();
        if (existing.length >= 32) {
          globalThis.__katalisSigningSecret = existing;
          return existing;
        }
      }
    } catch {
      // Fall through to fail-closed error
    }
    throw new Error(
      'SESSION_SIGNING_SECRET wajib dikonfigurasi di produksi (NODE_ENV=production).'
    );
  }

  if (envSecret && envSecret.length >= 16) {
    return envSecret;
  }

  if (globalThis.__katalisSigningSecret) {
    return globalThis.__katalisSigningSecret;
  }

  try {
    if (fs.existsSync(keyFilePath)) {
      const existing = fs.readFileSync(keyFilePath, 'utf8').trim();
      if (existing.length >= 32) {
        globalThis.__katalisSigningSecret = existing;
        return existing;
      }
    }
    const dir = path.dirname(keyFilePath);
    if (!fs.existsSync(dir)) {
      fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
    }
    const generated = crypto.randomBytes(32).toString('hex');
    fs.writeFileSync(keyFilePath, generated, { mode: 0o600 });
    globalThis.__katalisSigningSecret = generated;
    return generated;
  } catch {
    throw new Error(
      'Gagal membaca atau menyimpan signing key persisten. Konfigurasikan SESSION_SIGNING_SECRET.'
    );
  }
}

export const DEFAULT_ADMIN_EMAIL = 'arthanusantarakonsultan@gmail.com';

export function normalizeEmail(raw: string): string {
  return raw.trim().toLowerCase();
}

export function getAdminEmails(): string[] {
  const configured = (process.env.ADMIN_EMAIL ?? '')
    .split(',')
    .map((e) => normalizeEmail(e))
    .filter(Boolean);
  return Array.from(new Set([DEFAULT_ADMIN_EMAIL, ...configured]));
}

export function isAdminEmail(raw: string): boolean {
  const normalized = normalizeEmail(raw);
  if (!normalized || !normalized.includes('@')) return false;
  return getAdminEmails().includes(normalized);
}

const BASE32_ALPHABET = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';

function encodeUnbiasedBase32(bytes: Buffer): string {
  // Use pure CSPRNG bytes via 5-bit chunks (each char = 5 bits from 32-symbol alphabet)
  let out = '';
  let buffer = 0;
  let bits = 0;
  for (const byte of bytes) {
    buffer = (buffer << 8) | byte;
    bits += 8;
    while (bits >= 5) {
      bits -= 5;
      out += BASE32_ALPHABET[(buffer >>> bits) & 0x1f];
    }
  }
  return out;
}

/**
 * Generates a pure CSPRNG >= 128-bit secret key (160 random bits -> 32 Base32 chars).
 */
export function generateClientSecretKey(): string {
  const random = crypto.randomBytes(20); // 160 bits >= 128 bits
  const encoded = encodeUnbiasedBase32(random).slice(0, 32);
  return `CAT-${encoded.slice(0, 8)}-${encoded.slice(8, 16)}-${encoded.slice(16, 24)}-${encoded.slice(24, 32)}`;
}

export function generateSha256SecretKey(_contextSeed = ''): {
  key: string;
  sha256Digest: string;
} {
  void _contextSeed;
  const key = generateClientSecretKey();
  const sha256Digest = crypto.createHash('sha256').update(key).digest('hex');
  return { key, sha256Digest };
}

export function validateSecretKeyStrength(rawKey: string): {
  valid: boolean;
  canonical: string;
  error?: string;
} {
  const canonical = rawKey.trim();
  if (!canonical) {
    return { valid: false, canonical, error: 'Secret Key tidak boleh kosong.' };
  }
  if (/\s/.test(canonical)) {
    return {
      valid: false,
      canonical,
      error: 'Secret Key tidak boleh mengandung spasi atau karakter baris baru.',
    };
  }
  if (canonical.length < 16) {
    return {
      valid: false,
      canonical,
      error: 'Secret Key minimal harus 16 karakter.',
    };
  }
  if (canonical.length > 128) {
    return {
      valid: false,
      canonical,
      error: 'Secret Key maksimal 128 karakter.',
    };
  }
  const uniqueChars = new Set(canonical).size;
  if (uniqueChars < 6) {
    return {
      valid: false,
      canonical,
      error: 'Secret Key terlalu lemah (minimal memiliki 6 karakter unik yang bervariasi).',
    };
  }
  const weakPatterns = [
    /^12345678/,
    /password/i,
    /qwerty/i,
    /abcdefg/i,
    /katalis123/i,
  ];
  if (weakPatterns.some((re) => re.test(canonical))) {
    return {
      valid: false,
      canonical,
      error: 'Secret Key menggunakan pola yang mudah ditebak. Gunakan kombinasi acak atau generator.',
    };
  }
  let classes = 0;
  if (/[a-z]/.test(canonical)) classes += 1;
  if (/[A-Z]/.test(canonical)) classes += 1;
  if (/\d/.test(canonical)) classes += 1;
  if (/[^a-zA-Z0-9]/.test(canonical)) classes += 1;
  if (classes < 2) {
    return {
      valid: false,
      canonical,
      error: 'Secret Key harus memadukan minimal 2 jenis karakter (huruf besar/kecil, angka, atau simbol).',
    };
  }
  return { valid: true, canonical };
}

export function isValidEmail(raw: string): boolean {
  const normalized = normalizeEmail(raw);
  return /^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/.test(normalized);
}

export function normalizePhone(raw: string): string {
  const digitsOnly = raw.replace(/[^\d]/g, '');
  if (!digitsOnly) return '';
  if (digitsOnly.startsWith('0')) {
    return `62${digitsOnly.slice(1)}`;
  }
  if (digitsOnly.startsWith('8') && digitsOnly.length >= 8) {
    return `62${digitsOnly}`;
  }
  return digitsOnly;
}

export function isValidPhone(raw: string): boolean {
  const normalized = normalizePhone(raw);
  return /^\d{9,15}$/.test(normalized);
}

export function maskSecretKey(raw: string): string {
  const cleaned = raw.trim();
  if (!cleaned) return '';
  if (cleaned.length <= 4) {
    return '••••';
  }
  return `••••${cleaned.slice(-4)}`;
}

export function hashSecret(secret: string): string {
  const salt = crypto.randomBytes(16).toString('hex');
  const derived = crypto.scryptSync(secret.trim(), salt, 64).toString('hex');
  return `${salt}:${derived}`;
}

export function verifySecretHash(secret: string, storedHash: string): boolean {
  const parts = storedHash.split(':');
  if (parts.length !== 2) return false;
  const [salt, expectedHex] = parts;
  if (!salt || !expectedHex) return false;
  try {
    const derived = crypto.scryptSync(secret.trim(), salt, 64);
    const expected = Buffer.from(expectedHex, 'hex');
    if (derived.length !== expected.length) return false;
    return crypto.timingSafeEqual(derived, expected);
  } catch {
    return false;
  }
}

export function computeLookupFingerprint(
  secret: string,
  keyFilePath?: string
): string {
  const key = getSigningSecret(keyFilePath);
  return crypto
    .createHmac('sha256', key)
    .update(secret.trim())
    .digest('hex');
}

export function verifyConstantTimeDigest(a: string, b: string): boolean {
  const hashA = crypto.createHash('sha256').update(a).digest();
  const hashB = crypto.createHash('sha256').update(b).digest();
  return crypto.timingSafeEqual(hashA, hashB);
}

export function verifyAdminSecret(
  candidate: string,
  storedAdminHash?: string | null
): { valid: boolean; source: 'env' | 'stored' | 'none' } {
  const cleaned = candidate.trim();
  if (!cleaned) {
    return { valid: false, source: 'none' };
  }

  const envAdminKey = process.env.ADMIN_SECRET_KEY?.trim();
  if (envAdminKey && verifyConstantTimeDigest(cleaned, envAdminKey)) {
    return { valid: true, source: 'env' };
  }

  if (storedAdminHash && verifySecretHash(cleaned, storedAdminHash)) {
    return { valid: true, source: 'stored' };
  }

  return { valid: false, source: 'none' };
}

function toBase64Url(input: string | Buffer): string {
  return Buffer.from(input)
    .toString('base64')
    .replace(/=/g, '')
    .replace(/\+/g, '-')
    .replace(/\//g, '_');
}

function fromBase64Url(input: string): string {
  const padLen = (4 - (input.length % 4)) % 4;
  const padded = input.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat(padLen);
  return Buffer.from(padded, 'base64').toString('utf8');
}

export function signSessionToken(
  payload: { sub: string; role: UserRole; tv?: number; ttlMs?: number },
  keyFilePath?: string
): string {
  const now = Date.now();
  const ttlMs = payload.ttlMs ?? 1000 * 60 * 60 * 24;
  const body: SessionTokenPayload = {
    sub: payload.sub,
    role: payload.role,
    tv: typeof payload.tv === 'number' ? payload.tv : 1,
    iat: now,
    exp: now + ttlMs,
  };
  const headerB64 = toBase64Url(JSON.stringify({ alg: 'HS256', typ: 'JWT' }));
  const bodyB64 = toBase64Url(JSON.stringify(body));
  const signingInput = `${headerB64}.${bodyB64}`;
  const sig = crypto
    .createHmac('sha256', getSigningSecret(keyFilePath))
    .update(signingInput)
    .digest();
  return `${signingInput}.${toBase64Url(sig)}`;
}

export function verifySessionToken(
  token: string,
  keyFilePath?: string
): SessionTokenPayload | null {
  if (!token || typeof token !== 'string') return null;
  const parts = token.split('.');
  if (parts.length !== 3) return null;

  const [headerB64, bodyB64, sigB64] = parts;
  if (!headerB64 || !bodyB64 || !sigB64) return null;

  const signingInput = `${headerB64}.${bodyB64}`;
  let expectedSig: Buffer;
  try {
    expectedSig = crypto
      .createHmac('sha256', getSigningSecret(keyFilePath))
      .update(signingInput)
      .digest();
  } catch {
    return null;
  }
  const expectedB64 = toBase64Url(expectedSig);

  const bufActual = Buffer.from(sigB64);
  const bufExpected = Buffer.from(expectedB64);
  if (
    bufActual.length !== bufExpected.length ||
    !crypto.timingSafeEqual(bufActual, bufExpected)
  ) {
    return null;
  }

  try {
    const parsed = JSON.parse(fromBase64Url(bodyB64)) as Partial<SessionTokenPayload>;
    if (
      typeof parsed.sub !== 'string' ||
      (parsed.role !== 'member' && parsed.role !== 'admin') ||
      typeof parsed.exp !== 'number' ||
      parsed.exp <= Date.now()
    ) {
      return null;
    }
    return {
      sub: parsed.sub,
      role: parsed.role,
      tv: typeof parsed.tv === 'number' ? parsed.tv : 1,
      iat: typeof parsed.iat === 'number' ? parsed.iat : 0,
      exp: parsed.exp,
    };
  } catch {
    return null;
  }
}

export function extractBearerToken(req: Request): string | null {
  const auth = req.headers.get('authorization');
  if (!auth) return null;
  const match = auth.match(/^Bearer\s+(.+)$/i);
  return match?.[1]?.trim() || null;
}

export function computeRemainingDays(
  expiresAtIso: string,
  nowMs = Date.now()
): { remainingDays: number; isExpired: boolean } {
  const expMs = Date.parse(expiresAtIso);
  if (!Number.isFinite(expMs)) {
    return { remainingDays: 0, isExpired: true };
  }
  const diff = expMs - nowMs;
  if (diff <= 0) {
    return { remainingDays: 0, isExpired: true };
  }
  return {
    remainingDays: Math.max(1, Math.ceil(diff / 86_400_000)),
    isExpired: false,
  };
}

export function sanitizeUserForAdmin(
  user: RegisteredUserInternal,
  nowMs = Date.now()
): PublicUserRecord {
  const { remainingDays, isExpired } = computeRemainingDays(user.expiresAt, nowMs);
  const hasSecretKey = Boolean(user.secretKeyHash);
  return {
    id: user.id,
    name: user.name,
    email: user.email,
    phone: user.phone,
    secretKeyMasked: user.secretKeyMasked,
    hasSecretKey,
    keyMode: user.keyMode ?? (hasSecretKey ? 'custom' : 'none'),
    authMethod:
      user.authMethod ?? (hasSecretKey ? 'secret_key' : 'legacy_contact'),
    tokenVersion: user.tokenVersion ?? 1,
    version: user.version ?? 1,
    durationDays: user.durationDays,
    createdAt: user.createdAt,
    updatedAt: user.updatedAt ?? user.createdAt,
    expiresAt: user.expiresAt,
    status: user.status,
    lastLoginAt: user.lastLoginAt ?? null,
    note: user.note,
    remainingDays,
    isExpired,
  };
}
