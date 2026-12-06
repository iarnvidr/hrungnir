'use strict';

async function showLibrary() {
  const status = document.getElementById('status');
  const list = document.getElementById('library');
  try {
    const response = await fetch('/api/library', { credentials: 'same-origin', cache: 'no-store' });
    if (!response.ok) {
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
    status.textContent = 'Library unavailable.';
  }
}

showLibrary();
