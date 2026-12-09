'use strict';

const sessionKey = 'hrungnir-preview-session';
const requestOptions = { cache: 'no-store', credentials: 'omit', mode: 'same-origin', redirect: 'error' };

function readSession() {
  try {
    return sessionStorage.getItem(sessionKey);
  } catch {
    return null;
  }
}

function storeSession(session) {
  try {
    if (session === null) sessionStorage.removeItem(sessionKey);
    else sessionStorage.setItem(sessionKey, session);
  } catch {
    // The current page can use its in-memory session if storage is blocked.
  }
}

async function showLibrary() {
  const status = document.getElementById('status');
  const list = document.getElementById('library');
  try {
    const fragment = location.hash;
    if (fragment) history.replaceState(null, '', '/');
    const token = new URLSearchParams(fragment.slice(1)).get('t');
    let session;
    if (token !== null) {
      const response = await fetch('/api/session', {
        ...requestOptions,
        method: 'POST',
        // Keep the POST's Origin header without sending a Referer.
        referrerPolicy: 'same-origin',
        referrer: '',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ token }),
      });
      if (!response.ok) {
        status.textContent = response.status === 401 ? 'Browser preview link expired or already used.' : 'Browser preview unavailable.';
        return;
      }
      ({ session } = await response.json());
      if (typeof session !== 'string' || !/^[0-9a-f]{64}$/.test(session)) {
        status.textContent = 'Browser preview unavailable.';
        return;
      }
      storeSession(session);
    } else {
      session = readSession();
    }
    if (!session) {
      status.textContent = 'Open the one-time link from Hrungnir to start a browser preview session.';
      return;
    }

    const response = await fetch('/api/library', {
      ...requestOptions,
      headers: { Authorization: `Bearer ${session}` },
    });
    if (!response.ok) {
      if (response.status === 401) storeSession(null);
      status.textContent = response.status === 401 ? 'Browser preview session expired.' : 'Library unavailable.';
      return;
    }
    const items = await response.json();
    for (const { thread, cached_comments, collection } of items) {
      const row = document.createElement('li');
      const title = document.createElement('strong');
      title.textContent = thread.title || '(Untitled)';
      const details = document.createElement('span');
      const count = thread.comment_count ?? cached_comments;
      const fields = [];
      if (thread.subreddit) fields.push(`r/${thread.subreddit}`);
      fields.push(`${count} ${count === 1 ? 'comment' : 'comments'}`);
      if (collection) fields.push(`Collection: ${collection}`);
      details.textContent = ` — ${fields.join(' · ')}`;
      row.append(title, details);
      list.append(row);
    }
    status.textContent = items.length ? `Showing ${items.length} saved items.` : 'No saved Library items.';
  } catch {
    status.textContent = 'Library unavailable. The browser preview needs a live connection to Hrungnir. Read already-cached posts in the desktop app.';
  }
}

showLibrary();

if (window.isSecureContext && 'serviceWorker' in navigator) {
  // Registration failure must not block online preview.
  navigator.serviceWorker.register('/sw.js', { updateViaCache: 'none' }).catch(() => {});
}
