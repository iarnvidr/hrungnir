'use strict';

// Bump whenever index.html or app.js changes. The worker's new bytes trigger
// install; activation waits for tabs controlled by the previous worker to leave.
const VERSION = 1;
const PREFIX = 'hrungnir-pwa-shell-v';
const CACHE = `${PREFIX}${VERSION}`;
const SHELL = new Map([
  ['/', 'text/html'],
  ['/app.js', 'text/javascript'],
]);

self.addEventListener('install', event => {
  event.waitUntil((async () => {
    const assets = await Promise.all([...SHELL].map(async ([path, mime]) => {
      const url = new URL(path, self.location.origin).href;
      const response = await fetch(url, {
        cache: 'no-store', credentials: 'omit', mode: 'same-origin', redirect: 'error',
        referrerPolicy: 'no-referrer',
      });
      if (response.status !== 200 || response.type !== 'basic' || response.url !== url ||
          response.headers.get('Content-Type')?.split(';')[0] !== mime) {
        throw new Error('Invalid browser preview shell asset');
      }
      return [url, response];
    }));
    const cache = await caches.open(CACHE);
    // Never overwrite an existing version with different bytes. This keeps a
    // same-version update from replacing assets used by the active worker.
    for (const [url, response] of assets) {
      const existing = await cache.match(url);
      if (existing && await existing.text() !== await response.clone().text()) {
        throw new Error('Browser preview shell version must be bumped');
      }
    }
    await Promise.all(assets.map(async ([url, response]) => {
      if (!await cache.match(url)) await cache.put(url, response);
    }));
  })());
});

self.addEventListener('activate', event => {
  event.waitUntil((async () => {
    for (const name of await caches.keys()) {
      if (!name.startsWith(PREFIX)) continue;
      const version = name.slice(PREFIX.length);
      if (/^(0|[1-9][0-9]*)$/.test(version) && Number(version) < VERSION) {
        await caches.delete(name);
      }
    }
  })());
});

self.addEventListener('fetch', event => {
  const { request } = event;
  if (request.method !== 'GET' || request.headers.has('Authorization') || request.headers.has('Range')) return;
  const url = new URL(request.url);
  url.hash = '';
  const { origin } = self.location;
  const shellUrl = url.href;
  // Compare full URLs so even a bare '?' disqualifies a request.
  if ((shellUrl !== `${origin}/` || request.mode !== 'navigate') &&
      (shellUrl !== `${origin}/app.js` || request.destination !== 'script')) return;
  event.respondWith((async () => {
    // Prefer a live server; never mask its HTTP errors (including on port reuse).
    try {
      return await fetch(request);
    } catch (error) {
      const response = await caches.match(shellUrl, { cacheName: CACHE });
      if (response) return response;
      throw error;
    }
  })());
});
