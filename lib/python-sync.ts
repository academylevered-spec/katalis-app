import { execFile, spawnSync } from 'node:child_process';
import path from 'node:path';
import { promisify } from 'node:util';
import {
  validateCatalogJsonFallback,
  type ValidationOutcome,
} from './admin-schemas';
import { IMPORT_LIMITS } from './import-parser';
import type {
  AdminCatalogSection,
  ContentItem,
  KeywordItem,
  ProductItem,
  ProductViewCatalogEntry,
} from './types';

const execFileAsync = promisify(execFile);

const VALIDATOR_SCRIPT_PATH = path.resolve(
  process.cwd(),
  'scripts',
  'sync_validator.py'
);

let activePythonJobs = 0;
const MAX_CONCURRENT_PYTHON_JOBS = 2;
const pythonWaitQueue: (() => void)[] = [];

async function withPythonSemaphore<T>(fn: () => Promise<T>): Promise<T> {
  if (activePythonJobs >= MAX_CONCURRENT_PYTHON_JOBS) {
    await new Promise<void>((resolve) => pythonWaitQueue.push(resolve));
  }
  activePythonJobs += 1;
  try {
    return await fn();
  } finally {
    activePythonJobs -= 1;
    const next = pythonWaitQueue.shift();
    if (next) next();
  }
}

export function isPythonSyncAvailable(): boolean {
  try {
    const check = spawnSync('python3', ['--version'], {
      encoding: 'utf8',
      timeout: 2000,
      shell: false,
    });
    return check.status === 0;
  } catch {
    return false;
  }
}

export interface PythonValidationOptions {
  enrich?: boolean;
}

function isLiveEnrichAllowed(requested?: boolean): boolean {
  return Boolean(requested) && process.env.KATALIS_LIVE_ENRICH === 'true';
}

export async function validateWithPythonAsync(
  section: AdminCatalogSection,
  rawJson: string,
  options?: PythonValidationOptions
): Promise<
  ValidationOutcome<
    ContentItem | ProductItem | KeywordItem | ProductViewCatalogEntry
  >
> {
  if (Buffer.byteLength(rawJson, 'utf8') > IMPORT_LIMITS.MAX_BYTES) {
    return {
      ok: false,
      items: [],
      errors: ['Ukuran input melebihi batas maksimal 2MB.'],
      engine: 'typescript',
    };
  }

  const enrich = isLiveEnrichAllowed(options?.enrich);
  const args = [VALIDATOR_SCRIPT_PATH, section];
  if (enrich) {
    args.push('--enrich');
  }

  try {
    return await withPythonSemaphore(async () => {
      const child = execFileAsync('python3', args, {
        encoding: 'utf8',
        timeout: enrich ? 28_000 : 8_000,
        maxBuffer: 6 * 1024 * 1024,
      });
      if (child.child.stdin) {
        child.child.stdin.write(rawJson);
        child.child.stdin.end();
      }
      const { stdout } = await child;
      const parsed = JSON.parse(stdout) as {
        ok?: boolean;
        items?: (
          | ContentItem
          | ProductItem
          | KeywordItem
          | ProductViewCatalogEntry
        )[];
        errors?: string[];
        stats?: ValidationOutcome<unknown>['stats'];
      };

      // Never allow malformed/oversized/precision failures to fail open
      return {
        ok: Boolean(parsed.ok),
        items: Array.isArray(parsed.items) ? parsed.items : [],
        errors: Array.isArray(parsed.errors) ? parsed.errors : [],
        stats: parsed.stats,
        engine: 'python',
      };
    });
  } catch {
    // Only fall back to TypeScript validator when Python executable is unavailable or crashed,
    // and TypeScript validator enforces identical strict bounds and rules.
    return validateCatalogJsonFallback(section, rawJson);
  }
}

/**
 * Legacy synchronous wrapper kept only for existing synchronous callers/tests.
 */
export function validateAndNormalizeWithPython(
  section: AdminCatalogSection,
  rawJson: string,
  options?: PythonValidationOptions
): ValidationOutcome<
  ContentItem | ProductItem | KeywordItem | ProductViewCatalogEntry
> {
  if (Buffer.byteLength(rawJson, 'utf8') > IMPORT_LIMITS.MAX_BYTES) {
    return {
      ok: false,
      items: [],
      errors: ['Ukuran input melebihi batas maksimal 2MB.'],
      engine: 'typescript',
    };
  }

  const enrich = isLiveEnrichAllowed(options?.enrich);
  const args = [VALIDATOR_SCRIPT_PATH, section];
  if (enrich) {
    args.push('--enrich');
  }

  try {
    const proc = spawnSync('python3', args, {
      input: rawJson,
      encoding: 'utf8',
      timeout: enrich ? 28_000 : 8_000,
      maxBuffer: 6 * 1024 * 1024,
      shell: false,
    });

    if (proc.status === 0 && proc.stdout) {
      const parsed = JSON.parse(proc.stdout) as {
        ok?: boolean;
        items?: (
          | ContentItem
          | ProductItem
          | KeywordItem
          | ProductViewCatalogEntry
        )[];
        errors?: string[];
        stats?: ValidationOutcome<unknown>['stats'];
      };

      return {
        ok: Boolean(parsed.ok),
        items: Array.isArray(parsed.items) ? parsed.items : [],
        errors: Array.isArray(parsed.errors) ? parsed.errors : [],
        stats: parsed.stats,
        engine: 'python',
      };
    }
  } catch {
    // Fall back to strict TypeScript validation if Python runtime is absent
  }

  return validateCatalogJsonFallback(section, rawJson);
}
