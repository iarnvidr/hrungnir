'use strict';
const SHELL = 'hrungnir-test-shell-10';
const FILES = 'hrungnir-test-files';
const paths = ['/', '/app.js', '/feed.js', '/discussion.js', '/style.css', '/manifest.webmanifest',
  '/icon.png', '/icon-512.png', '/Cinzel.ttf', '/reader.wasm', '/storage.js', '/mobile.js',
  '/suggest.js', '/communities.txt', '/refresh.js', '/downloads.js'];

self.addEventListener('install', event => event.waitUntil((async () => {
  const cache = await caches.open(SHELL);
  await cache.addAll(paths);
  await self.skipWaiting();
})()));

self.addEventListener('activate', event => event.waitUntil((async () => {
  for (const name of await caches.keys()) {
    if (name.startsWith('hrungnir-test-shell-') && name !== SHELL) await caches.delete(name);
  }
  await self.clients.claim();
})()));

async function media(request) {
  const cached = await (await caches.open(FILES)).match(request.url);
  if (!cached) return fetch(request);
  const range = request.headers.get('Range');
  if (!range) return cached;
  const m = /^bytes=(\d*)-(\d*)$/.exec(range);
  const blob = await cached.blob();
  const start = m?.[1] ? Number(m[1]) : Math.max(0, blob.size - Number(m?.[2]));
  const end = m?.[1] && m[2] ? Math.min(Number(m[2]), blob.size - 1) : blob.size - 1;
  if (!m || start > end) return new Response(null, {status:416});
  return new Response(blob.slice(start,end+1), {status:206, headers:{
    'Accept-Ranges':'bytes','Content-Type':blob.type,'Content-Length':String(end-start+1),
    'Content-Range':'bytes ' + start + '-' + end + '/' + blob.size
  }});
}

self.addEventListener('fetch', event => {
  const req = event.request;
  const url = new URL(req.url);
  if (url.origin !== location.origin) {
    event.respondWith(Response.error());
    return;
  }
  if (req.method !== 'GET') return;
  // A session renewal must reach the login proxy even with a cached shell.
  if (req.mode==='navigate' && url.pathname==='/' && url.search==='?signin') return;
  if (url.pathname.startsWith('/files/')) event.respondWith(media(req));
  else if (paths.includes(url.pathname)) event.respondWith((async () => {
    const cache = await caches.open(SHELL);
    return (await cache.match(url.pathname)) || fetch(req);
  })());
});
