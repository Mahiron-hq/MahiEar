export {};

declare const self: ServiceWorkerGlobalScope;
declare const __VERSION__: string;
declare const __ASSETS__: string[];

const VERSION = __VERSION__;
const ASSETS = __ASSETS__;
const SHELL = `mahiear-shell-${VERSION}`;
const AUDIO_CACHES = ['mahiear-audio-v1', 'mahiear-audio-temp-v1'];
const AUDIO = /^\/a\/[0-9a-f]{24}\.mp3$/;
// keep in sync with lib/routes.ts
const APP_ROUTE =
  /^\/(?:|index\.html|settings|data|order|(?:(?!(?:a|api|assets|errors|icons|prep|select|playlist|stats|settings|data|order|index|admin|static|well-known)(?:\/|$))(?=[a-z0-9-]{1,64}(?:\/|$))[a-z0-9]+(?:-[a-z0-9]+)*(?:\/(?:prep|prep\/selective|prep\/random|prep\/result|prep\/selective\/result|prep\/random\/result|select|playlist|playlist\/[0-9a-f]{24}|stats))?)|prep|prep\/selective|prep\/random|prep\/result|prep\/selective\/result|prep\/random\/result|select|playlist|playlist\/[0-9a-f]{24}|stats)\/?$/;

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches.open(SHELL).then(async (cache) => {
      const required = (a: string) => a === '/index.html' || /^\/assets\/.+\.(js|css)$/.test(a);
      await Promise.all(
        ASSETS.map(async (a) => {
          try {
            const res = await fetch(new Request(a, { cache: 'reload' }));
            if (!res.ok) throw new Error(`${a}: ${res.status}`);
            await cache.put(a, res);
          } catch (e) {
            if (required(a)) throw e;
          }
        }),
      );
    }),
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    (async () => {
      const keys = await caches.keys();
      await Promise.all(keys.filter((k) => k.startsWith('mahiear-shell-') && k !== SHELL).map((k) => caches.delete(k)));
      await self.clients.claim();
    })(),
  );
});

self.addEventListener('message', (event) => {
  if (event.data === 'skip-waiting') void self.skipWaiting();
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;
  const url = new URL(req.url);
  if (url.origin !== self.location.origin || url.pathname.startsWith('/api/')) return;
  if (AUDIO.test(url.pathname)) {
    // excerpts play only inside the site, a link opened directly is refused
    event.respondWith(req.mode === 'navigate' ? forbidden() : audio(req, url));
    return;
  }
  if (req.mode === 'navigate') {
    event.respondWith(APP_ROUTE.test(url.pathname) ? shell('/index.html', req) : unknownPage(req));
    return;
  }
  event.respondWith(shell(url.pathname, req));
});

async function forbidden(): Promise<Response> {
  const headers = { 'Content-Type': 'text/html; charset=utf-8', 'Cache-Control': 'no-store' };
  try {
    const cache = await caches.open(SHELL);
    const page = (await cache.match('/errors/403.html')) ?? (await fetch('/errors/403.html'));
    if (page.ok) return new Response(await page.text(), { status: 403, headers });
  } catch {
    return new Response('Доступ запрещён', { status: 403, headers });
  }
  return new Response('Доступ запрещён', { status: 403, headers });
}

async function unknownPage(req: Request): Promise<Response> {
  try {
    const ctrl = new AbortController();
    const t = setTimeout(() => ctrl.abort(), 4000);
    const res = await fetch(req, { signal: ctrl.signal });
    clearTimeout(t);
    return res;
  } catch {
    const cache = await caches.open(SHELL);
    return (await cache.match('/index.html')) ?? new Response('Нет соединения', { status: 503 });
  }
}

async function shell(path: string, req: Request): Promise<Response> {
  const cache = await caches.open(SHELL);
  const hit = await cache.match(path);
  if (hit) return hit;
  const res = await fetch(req);
  if (res.ok && res.status === 200 && path.startsWith('/assets/')) void cache.put(path, res.clone());
  return res;
}

async function cachedAudio(url: string): Promise<Response | undefined> {
  for (const name of AUDIO_CACHES) {
    const c = await caches.open(name);
    const hit = await c.match(url);
    if (hit) return hit;
  }
  return undefined;
}

async function audio(req: Request, url: URL): Promise<Response> {
  const hit = await cachedAudio(url.href);
  if (!hit) return fetch(req);
  const range = req.headers.get('range');
  if (!range) return hit;
  const blob = await hit.blob();
  const r = parseRange(range, blob.size);
  if (!r) {
    return new Response(null, { status: 416, headers: { 'Content-Range': `bytes */${blob.size}` } });
  }
  return new Response(blob.slice(r.start, r.end + 1), {
    status: 206,
    headers: {
      'Content-Type': 'audio/mpeg',
      'Content-Length': String(r.end - r.start + 1),
      'Content-Range': `bytes ${r.start}-${r.end}/${blob.size}`,
      'Accept-Ranges': 'bytes',
    },
  });
}

function parseRange(header: string, size: number): { start: number; end: number } | null {
  const m = /^bytes=(\d*)-(\d*)$/.exec(header.trim());
  if (!m || size === 0) return null;
  const [, a = '', b = ''] = m;
  let start: number;
  let end: number;
  if (a === '') {
    if (b === '') return null;
    start = Math.max(0, size - Number(b));
    end = size - 1;
  } else {
    start = Number(a);
    end = b === '' ? size - 1 : Math.min(Number(b), size - 1);
  }
  return start <= end && start < size ? { start, end } : null;
}
