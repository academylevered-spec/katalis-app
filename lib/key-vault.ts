import crypto from 'crypto';
import { getSigningSecret } from './auth';

/** Enkripsi dua arah Secret Key klien agar Admin bisa menyalinnya kembali.
 *  Login tetap diverifikasi lewat hash. Kunci enkripsi diturunkan dari
 *  SESSION_SIGNING_SECRET: bila diganti, key lama tidak bisa dibaca lagi. */
function vaultKey(): Buffer {
  return crypto.createHash('sha256').update(`key-vault:${getSigningSecret()}`).digest();
}

export function sealSecret(plain: string): string {
  const iv = crypto.randomBytes(12);
  const cipher = crypto.createCipheriv('aes-256-gcm', vaultKey(), iv);
  const data = Buffer.concat([cipher.update(plain.trim(), 'utf8'), cipher.final()]);
  return [iv, cipher.getAuthTag(), data].map((b) => b.toString('base64')).join('.');
}

export function openSecret(sealed: string): string | null {
  try {
    const [iv, tag, data] = sealed.split('.').map((s) => Buffer.from(s, 'base64'));
    const decipher = crypto.createDecipheriv('aes-256-gcm', vaultKey(), iv, { authTagLength: 16 });
    decipher.setAuthTag(tag);
    return Buffer.concat([decipher.update(data), decipher.final()]).toString('utf8');
  } catch {
    return null;
  }
}
