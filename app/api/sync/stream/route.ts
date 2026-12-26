import { NextRequest } from 'next/server';
import { authenticateRequest } from '@/lib/api-auth';
import { subscribePgSync } from '@/lib/pg-store';
import {
  getSyncBus,
  getWorkspaceSnapshot,
  validateActiveAdminSession,
  validateActiveMemberSession,
  type SyncBusEvent,
} from '@/lib/server-store';

export const dynamic = 'force-dynamic';
export const runtime = 'nodejs';

const HEARTBEAT_MS = 25_000;

export async function GET(req: NextRequest) {
  const auth = authenticateRequest(req);
  if (!auth.ok) return auth.response;

  const encoder = new TextEncoder();
  const userId = auth.session.id;
  const role = auth.session.role;
  const tokenVersion = auth.tokenPayload.tv;
  const bus = getSyncBus();

  let cleanupFn: (() => void) | null = null;

  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      const sendEvent = (eventName: string, payload: unknown) => {
        try {
          controller.enqueue(
            encoder.encode(`event: ${eventName}\ndata: ${JSON.stringify(payload)}\n\n`)
          );
        } catch {
          // Stream already closed
        }
      };

      const snap = getWorkspaceSnapshot();
      let lastObservedSyncVersion = snap.syncVersion;
      sendEvent('connected', {
        syncVersion: snap.syncVersion,
        updatedAt: snap.updatedAt,
      });

      const onSync = (event: SyncBusEvent) => {
        if (event.syncVersion > lastObservedSyncVersion) {
          lastObservedSyncVersion = event.syncVersion;
        }
        if (
          event.type === 'session_invalidated' &&
          role === 'member' &&
          event.userId === userId
        ) {
          sendEvent('session_invalidated', {
            reason: 'Akses akun Anda telah diubah atau Secret Key diganti oleh Admin.',
          });
          return;
        }
        if (event.type === 'admin_updated' && role !== 'admin') {
          return;
        }
        // Event request hanya untuk pemohon; jangan bocorkan data user lain.
        if (event.type === 'request_updated') {
          if (role !== 'admin' && event.userId && event.userId !== userId) return;
          sendEvent('request_updated', {
            type: 'request_updated',
            scope: 'requests',
            syncVersion: event.syncVersion,
            ids: event.ids ?? [],
            timestamp: event.timestamp,
          });
          return;
        }
        if (event.type === 'catalog_updated' || event.type === 'admin_updated') {
          sendEvent(event.type, {
            type: event.type,
            scope: event.scope ?? (event.section === 'categories' ? 'categories' : 'all'),
            syncVersion: event.syncVersion,
            ids: event.ids ?? [],
            timestamp: event.timestamp,
          });
          return;
        }
        sendEvent(event.type, {
          type: event.type,
          scope: 'all',
          syncVersion: event.syncVersion,
          timestamp: event.timestamp,
        });
      };

      bus.on('sync', onSync);

      let unsubscribePg: (() => void) | null = null;
      void subscribePgSync((payload) => {
        const type = payload.type;
        if (type === 'catalog_updated' || type === 'admin_updated') {
          sendEvent(String(type), {
            type,
            scope: typeof payload.scope === 'string' ? payload.scope : 'all',
            syncVersion: Number(payload.syncVersion ?? 0),
            ids: Array.isArray(payload.ids) ? payload.ids.map(String) : [],
            timestamp: String(payload.timestamp ?? new Date().toISOString()),
          });
        }
      })
        .then((unsub) => {
          unsubscribePg = unsub;
        })
        .catch(() => {
          // Langganan cross-instance bersifat best-effort; SSE lokal dan
          // polling fallback tetap berjalan tanpa Postgres.
          unsubscribePg = null;
        });

      const crossInstanceCheck = setInterval(() => {
        try {
          if (role === 'member') {
            const check = validateActiveMemberSession(userId, tokenVersion);
            if (!check.valid) {
              sendEvent('session_invalidated', { reason: check.reason });
              cleanupFn?.();
              return;
            }
          } else if (role === 'admin') {
            const check = validateActiveAdminSession(tokenVersion);
            if (!check.valid) {
              sendEvent('session_invalidated', { reason: check.reason });
              cleanupFn?.();
              return;
            }
          }

          const latest = getWorkspaceSnapshot();
          if (latest.syncVersion > lastObservedSyncVersion) {
            lastObservedSyncVersion = latest.syncVersion;
            sendEvent('catalog_updated', {
              type: 'catalog_updated',
              scope: 'all',
              syncVersion: latest.syncVersion,
              timestamp: latest.updatedAt,
            });
          }
        } catch {
          // Ignore transient poll errors
        }
      }, 2_500);

      const keepAlive = setInterval(() => {
        try {
          controller.enqueue(encoder.encode(`: keepalive ${Date.now()}\n\n`));
        } catch {
          // ignore
        }
      }, HEARTBEAT_MS);

      cleanupFn = () => {
        clearInterval(keepAlive);
        clearInterval(crossInstanceCheck);
        bus.off('sync', onSync);
        unsubscribePg?.();
        unsubscribePg = null;
      };

      req.signal.addEventListener('abort', () => {
        cleanupFn?.();
        try {
          controller.close();
        } catch {
          // ignore
        }
      });
    },
    cancel() {
      cleanupFn?.();
    },
  });

  return new Response(stream, {
    headers: {
      'Content-Type': 'text/event-stream; charset=utf-8',
      'Cache-Control': 'no-cache, no-transform',
      Connection: 'keep-alive',
      'X-Accel-Buffering': 'no',
    },
  });
}
