import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, it } from 'node:test';
import {
  DEFAULT_ADMIN_EMAIL,
  generateClientSecretKey,
  generateSha256SecretKey,
  isAdminEmail,
  normalizeEmail,
  normalizePhone,
  signSessionToken,
  validateSecretKeyStrength,
  verifySessionToken,
} from './auth';
import {
  authenticateAdmin,
  authenticateUnifiedIdentifier,
  claimInitialAdminSecret,
  deleteCatalogItem,
  findMemberForLogin,
  getAdminOverview,
  getStoreState,
  getWorkspaceSnapshot,
  needsAdminSetup,
  registerUser,
  resetStoreCacheForTests,
  rotateAdminSecretKey,
  rotateUserSecretKey,
  updateUser,
  upsertCatalogItems,
  validateActiveMemberSession,
} from './server-store';

function createTempPaths() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'katalis-store-test-'));
  return {
    dir,
    storePath: path.join(dir, 'store.json'),
    keyPath: path.join(dir, '.signing-key'),
  };
}

const cleanupDirs: string[] = [];

afterEach(() => {
  resetStoreCacheForTests();
  while (cleanupDirs.length > 0) {
    const d = cleanupDirs.pop();
    if (d && fs.existsSync(d)) {
      fs.rmSync(d, { recursive: true, force: true });
    }
  }
});

describe('Auth Hardening, Secret Key Lifecycle & Real-Time Store', () => {
  it('normalizes Indonesian phones and emails consistently', () => {
    assert.equal(
      normalizeEmail('  Creator.ID@Gmail.com '),
      'creator.id@gmail.com'
    );
    assert.equal(normalizePhone('0812-3456-7890'), '6281234567890');
    assert.equal(normalizePhone('+62 813 9988 7766'), '6281399887766');
  });

  it('supports one-time strong admin secret setup and blocks second public claim', () => {
    const { dir, storePath } = createTempPaths();
    cleanupDirs.push(dir);
    delete process.env.ADMIN_SECRET_KEY;

    assert.equal(needsAdminSetup(storePath).needsAdminSetup, true);
    const weakClaim = claimInitialAdminSecret('short-key', storePath);
    assert.equal(weakClaim.ok, false);

    const claim1 = claimInitialAdminSecret(
      'AdminRahasia99!Katalis',
      storePath
    );
    assert.equal(claim1.ok, true);
    assert.equal(needsAdminSetup(storePath).needsAdminSetup, false);

    const claim2 = claimInitialAdminSecret(
      'AnotherSecret88!Katalis',
      storePath
    );
    assert.equal(claim2.ok, false);

    assert.equal(
      authenticateAdmin('AdminRahasia99!Katalis', storePath).ok,
      true
    );
    assert.equal(authenticateAdmin('WrongSecret123456!', storePath).ok, false);
  });

  it('registers client with explicit key modes, rejects conflicts, and verifies strong secret key login', () => {
    const { dir, storePath, keyPath } = createTempPaths();
    cleanupDirs.push(dir);

    // Reject conflicting keyMode options
    const conflict1 = registerUser(
      {
        name: 'Konflik Mode',
        keyMode: 'custom',
        generateKey: true,
        secretKey: 'KTL-NADIA-30-Xy9@Z2',
        durationDays: 30,
      },
      storePath,
      keyPath
    );
    assert.equal(conflict1.ok, false);
    if (!conflict1.ok) assert.equal(conflict1.status, 400);

    // Reject 'none' without verified auth method
    const noneRejected = registerUser(
      {
        name: 'Tanpa Key',
        email: 'tanpa@gmail.com',
        keyMode: 'none',
        durationDays: 30,
      },
      storePath,
      keyPath
    );
    assert.equal(noneRejected.ok, false);

    // Reject weak custom key
    const weakRejected = registerUser(
      {
        name: 'Weak Key',
        keyMode: 'custom',
        secretKey: 'password123',
        durationDays: 30,
      },
      storePath,
      keyPath
    );
    assert.equal(weakRejected.ok, false);

    // Custom strong key registration
    const customKey = 'KTL-NADIA-30-Xy9@Z2';
    const reg = registerUser(
      {
        name: 'Nadia Creator',
        email: 'Nadia.Glow@gmail.com',
        phone: '0812-9000-1122',
        keyMode: 'custom',
        secretKey: customKey,
        durationDays: 30,
      },
      storePath,
      keyPath
    );

    assert.equal(reg.ok, true);
    if (!reg.ok) return;
    assert.equal(reg.user.remainingDays, 30);
    assert.equal(reg.user.isExpired, false);
    assert.equal(reg.user.hasSecretKey, true);
    assert.equal(reg.issuedKey, customKey);

    // Reject email-only or phone-only login without secretKey
    const emailOnly = findMemberForLogin(
      'nadia.glow@gmail.com',
      storePath,
      keyPath
    );
    assert.equal(emailOnly.ok, false);
    if (!emailOnly.ok) assert.equal(emailOnly.status, 401);

    const phoneOnly = findMemberForLogin(
      '+62 812 9000 1122',
      storePath,
      keyPath
    );
    assert.equal(phoneOnly.ok, false);

    // Allow login with email/phone + matching secretKey, or direct secretKey
    const byEmailAndKey = findMemberForLogin(
      'nadia.glow@gmail.com',
      storePath,
      keyPath,
      Date.now(),
      { secretKey: customKey }
    );
    assert.equal(byEmailAndKey.ok, true);

    const byDirectKey = findMemberForLogin(customKey, storePath, keyPath);
    assert.equal(byDirectKey.ok, true);
    if (byDirectKey.ok) assert.equal(byDirectKey.matchedBy, 'secretKey');

    // Verify Bearer token roundtrip with tokenVersion
    const token = signSessionToken(
      { sub: reg.user.id, role: 'member', tv: reg.user.tokenVersion },
      keyPath
    );
    const decoded = verifySessionToken(token, keyPath);
    assert.equal(decoded?.sub, reg.user.id);
    assert.equal(decoded?.role, 'member');
    assert.equal(decoded?.tv, 1);

    // Ensure getAdminOverview never exposes plaintext key, hash, or fingerprint
    const overview = getAdminOverview(true, storePath);
    const serialized = JSON.stringify(overview);
    assert.equal(serialized.includes(customKey), false);
    assert.equal(serialized.includes('secretKeyHash'), false);
    assert.equal(serialized.includes('secretKeyFingerprint'), false);
  });

  it('supports atomic CSPRNG key generation, idempotency without plaintext cache, and key rotation', () => {
    const { dir, storePath, keyPath } = createTempPaths();
    cleanupDirs.push(dir);

    const kA = generateClientSecretKey();
    const kB = generateClientSecretKey();
    assert.notEqual(kA, kB);
    assert.equal(validateSecretKeyStrength(kA).valid, true);
    // Prefix + >= 160 bits CSPRNG entropy (hex segments or equivalent)
    assert.ok(kA.length >= 30);

    const idem = 'idem-create-1';
    const reg = registerUser(
      {
        name: 'Auto Client',
        email: 'autoclient@gmail.com',
        keyMode: 'auto',
        generateKey: true,
        durationDays: 30,
        idempotencyKey: idem,
      },
      storePath,
      keyPath
    );
    assert.equal(reg.ok, true);
    if (!reg.ok || !reg.issuedKey) return;
    const firstKey = reg.issuedKey;

    // Replay returns user WITHOUT plaintext key, and no duplicate user created
    const replay = registerUser(
      {
        name: 'Auto Client',
        email: 'autoclient@gmail.com',
        keyMode: 'auto',
        generateKey: true,
        durationDays: 30,
        idempotencyKey: idem,
      },
      storePath,
      keyPath
    );
    assert.equal(replay.ok, true);
    if (replay.ok) {
      assert.equal(replay.user.id, reg.user.id);
      assert.equal(replay.issuedKey, null);
      assert.equal(replay.idempotentReplay, true);
    }

    const storeAfterCreate = getStoreState(storePath);
    assert.equal(
      JSON.stringify(storeAfterCreate.idempotencyRecords).includes(firstKey),
      false
    );

    // Version conflict returns 409 on stale expectedVersion
    const staleRotate = rotateUserSecretKey(
      reg.user.id,
      { mode: 'auto', expectedVersion: 99 },
      storePath,
      keyPath
    );
    assert.equal(staleRotate.ok, false);
    if (!staleRotate.ok) assert.equal(staleRotate.status, 409);

    // Atomic rotation invalidates old key & increments tokenVersion
    const rotated = rotateUserSecretKey(
      reg.user.id,
      { mode: 'auto', expectedVersion: reg.user.version, idempotencyKey: 'rot-1' },
      storePath,
      keyPath
    );
    assert.equal(rotated.ok, true);
    if (!rotated.ok || !rotated.issuedKey) return;
    const secondKey = rotated.issuedKey;
    assert.notEqual(secondKey, firstKey);
    assert.equal(rotated.user.tokenVersion, 2);
    assert.equal(rotated.user.version, 2);

    // Old key fails immediately; old tokenVersion invalidated
    assert.equal(findMemberForLogin(firstKey, storePath, keyPath).ok, false);
    assert.equal(
      validateActiveMemberSession(reg.user.id, 1, storePath).valid,
      false
    );

    // New key + new tokenVersion succeeds
    assert.equal(findMemberForLogin(secondKey, storePath, keyPath).ok, true);
    assert.equal(
      validateActiveMemberSession(reg.user.id, 2, storePath).valid,
      true
    );
  });

  it('blocks expired or revoked members immediately on login and session check', () => {
    const { dir, storePath, keyPath } = createTempPaths();
    cleanupDirs.push(dir);

    const reg = registerUser(
      {
        name: 'Bima Affiliate',
        email: 'bima@gmail.com',
        keyMode: 'auto',
        durationDays: 7,
      },
      storePath,
      keyPath
    );
    assert.equal(reg.ok, true);
    if (!reg.ok || !reg.issuedKey) return;

    // Simulate 8 days later -> expired
    const eightDaysLater = Date.now() + 8 * 86_400_000;
    const expiredLogin = findMemberForLogin(
      reg.issuedKey,
      storePath,
      keyPath,
      eightDaysLater
    );
    assert.equal(expiredLogin.ok, false);
    const expiredSession = validateActiveMemberSession(
      reg.user.id,
      reg.user.tokenVersion,
      storePath,
      eightDaysLater
    );
    assert.equal(expiredSession.valid, false);

    // Revoke access by Admin
    const revoked = updateUser(
      reg.user.id,
      { status: 'revoked' },
      storePath,
      keyPath
    );
    assert.equal(revoked.ok, true);
    const revokedLogin = findMemberForLogin(reg.issuedKey, storePath, keyPath);
    assert.equal(revokedLogin.ok, false);

    // Reactivate + extend 30 days
    const extended = updateUser(
      reg.user.id,
      { status: 'active', extendDays: 30 },
      storePath,
      keyPath
    );
    assert.equal(extended.ok, true);
    if (extended.ok) {
      assert.equal(extended.user.status, 'active');
      assert.ok(extended.user.remainingDays >= 30);
    }
  });

  it('syncs catalog upserts/deletes across workspace snapshot and admin overview', () => {
    const { dir, storePath } = createTempPaths();
    cleanupDirs.push(dir);

    const beforeVersion = getWorkspaceSnapshot(storePath).syncVersion;
    upsertCatalogItems(
      'product-view',
      [
        {
          product_id: '1799000111222',
          campaign: {
            product_id: '1799000111222',
            harga_idr: 99000,
            komisi_persen: 12,
            komisi_idr: 11880,
            total_sales: 5400,
            tren: 'naik',
            pertumbuhan_persen: 84.5,
            analisis: 'Konversi kuat di konten demo.',
            tingkat_keyakinan: 'tinggi',
            market: 'Indonesia',
            periode: '2026-12-01 hingga 2026-12-15',
            kategori: 'Beauty & Skincare',
            catatan: 'Uploaded via admin JSON',
            relevantContentIds: ['vid_901'],
            videos: [
              {
                video_id: '7713946925740854549',
                sales: 1200,
                engagement_rate: 8.5,
              },
            ],
          },
          updatedAt: new Date().toISOString(),
        },
      ],
      'python',
      'json-import',
      storePath
    );

    const snap = getWorkspaceSnapshot(storePath);
    assert.equal(snap.syncVersion, beforeVersion + 1);
    assert.equal(
      snap.productViewRecords['1799000111222']?.campaign
        .relevantContentIds?.[0],
      'vid_901'
    );

    const overview = getAdminOverview(true, storePath);
    assert.equal(overview.syncLogs[0]?.engine, 'python');

    assert.equal(
      deleteCatalogItem('product-view', '1799000111222', storePath),
      true
    );
    assert.equal(
      getWorkspaceSnapshot(storePath).productViewRecords['1799000111222'],
      undefined
    );
  });

  it('requires Admin Secret Key even when Admin email is entered and rotates admin credentials', () => {
    const { dir, storePath, keyPath } = createTempPaths();
    cleanupDirs.push(dir);
    delete process.env.ADMIN_SECRET_KEY;

    assert.equal(
      isAdminEmail(`  ${DEFAULT_ADMIN_EMAIL.toUpperCase()}  `),
      true
    );

    // Email-only admin login MUST be blocked
    const emailOnlyAdmin = authenticateUnifiedIdentifier(
      'ArthaNusantaraKonsultan@gmail.com',
      storePath,
      keyPath
    );
    assert.equal(emailOnlyAdmin.ok, false);
    if (!emailOnlyAdmin.ok) {
      assert.equal(emailOnlyAdmin.reason, 'admin_secret_required');
    }

    // Cannot register admin email as a member
    const dupAdmin = registerUser(
      {
        name: 'Fake',
        email: DEFAULT_ADMIN_EMAIL,
        keyMode: 'auto',
        durationDays: 30,
      },
      storePath,
      keyPath
    );
    assert.equal(dupAdmin.ok, false);

    // SHA-256 key generation & member auto-detection
    const k1 = generateSha256SecretKey('Nadia');
    const k2 = generateSha256SecretKey('Nadia');
    assert.notEqual(k1.key, k2.key);
    assert.ok(k1.sha256Digest.length >= 64);

    const reg = registerUser(
      {
        name: 'Nadia SHA',
        email: 'nadia.sha@gmail.com',
        keyMode: 'custom',
        secretKey: k1.key,
        durationDays: 30,
      },
      storePath,
      keyPath
    );
    assert.equal(reg.ok, true);

    const memberUnified = authenticateUnifiedIdentifier(
      k1.key,
      storePath,
      keyPath
    );
    assert.equal(memberUnified.ok, true);
    if (memberUnified.ok) {
      assert.equal(memberUnified.role, 'member');
      assert.equal(memberUnified.matchedBy, 'secretKey');
    }

    // Rotate Admin Secret Key and authenticate with Admin Email + Admin Secret Key
    const rotated = rotateAdminSecretKey(undefined, storePath);
    assert.equal(rotated.ok, true);
    if (rotated.ok) {
      const adminByKey = authenticateUnifiedIdentifier(
        rotated.key,
        storePath,
        keyPath
      );
      assert.equal(adminByKey.ok, true);
      if (adminByKey.ok) {
        assert.equal(adminByKey.role, 'admin');
        assert.equal(adminByKey.matchedBy, 'admin_secret');
      }

      const adminEmailWithKey = authenticateUnifiedIdentifier(
        DEFAULT_ADMIN_EMAIL,
        storePath,
        keyPath,
        Date.now(),
        { secretKey: rotated.key }
      );
      assert.equal(adminEmailWithKey.ok, true);
      if (adminEmailWithKey.ok) {
        assert.equal(adminEmailWithKey.role, 'admin');
      }
    }

    // Unregistered key rejected cleanly
    const unknown = authenticateUnifiedIdentifier(
      'UNKNOWN-KEY-12345678',
      storePath,
      keyPath
    );
    assert.equal(unknown.ok, false);
    if (!unknown.ok) {
      assert.equal(unknown.reason, 'not_registered');
    }
  });
});
