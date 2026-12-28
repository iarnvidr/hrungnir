"""The only networked process in the PWA stack. All acquisition uses Hrungnir."""
import hashlib
import os
from pathlib import Path
import signal
import subprocess
import time
import json
import shutil
from urllib.parse import urljoin, urlsplit

from shared import CACHE, QUEUE, JOB, POST, SUB, ASSET, publish, read, validate, feed_slug

DATA = Path('/data')
INDEX = CACHE / 'index.json'
PROG = '/opt/hrungnir/hrungnir'
DISCOVERY_INTERVAL = 6 * 3600


def observe(threads, *, backfill=False):
    """Only trust community fields from captured threads. Never learn raw input."""
    path = CACHE / 'communities.json'
    previous = read(path, {'names': []})
    found = {}
    for thread in threads:
        if not isinstance(thread, dict):
            continue
        name = thread.get('subreddit')
        if not isinstance(name, str) or not name.isascii():
            continue
        key = name.lower()
        if SUB.fullmatch(key) and not key.startswith('u_') and key not in ('saved_links', 'popular', 'all'):
            found.setdefault(key, name)
    if not found and not backfill:
        return
    before = {name.lower(): name for name in previous['names']}
    # Refresh the position of reobserved names without changing display case.
    ordered = list(dict.fromkeys([*found, *before]))[:50_000]
    names = [before.get(key) or found[key] for key in ordered]
    if names != previous['names'] or not path.exists():
        publish(path, {'names': names, 'updated': int(time.time())})


def seed_directory():
    if (CACHE / 'communities.json').exists():
        return

    def cached():
        for path in CACHE.glob('t3_*.json'):
            if POST.fullmatch(path.stem) and not path.is_symlink():
                try:
                    yield read(path)
                except (ValueError, OSError):
                    continue
    observe(cached(), backfill=True)


def discover(now):
    """Sample Popular on an idle worker without replacing user feeds."""
    state = QUEUE / 'directory-refresh.json'
    plan = read(state, {})
    if (now < plan.get('next', 0) or any(QUEUE.glob('*.job')) or
            shutil.disk_usage(CACHE).free < 2 * 1024**3):
        return
    # A failed upstream or a restart must not cause a tight retry loop.
    publish(state, {'next': now + DISCOVERY_INTERVAL})
    result = cli('fetch-reddit', 'popular', '--sort', 'hot', '--period', 'day', '--pages', '2')['result']
    observe(result['threads'])
    print('Community directory refreshed from', len(result['threads']), 'posts', flush=True)


def cli(*args, preview=None):
    env = os.environ.copy()
    if preview:
        env['HRUNGNIR_CLI_PREVIEW'] = '1'
    with subprocess.Popen([PROG, '--cli', '--data-dir', str(DATA), *args],
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True, env=env) as proc:
        deadline = time.monotonic() + 180
        try:
            # communicate retains both pipes across timeouts. Once the first
            # line arrives, stop polling and wait for the full listing.
            while True:
                try:
                    remaining = max(0, deadline - time.monotonic())
                    output, log = proc.communicate(timeout=min(0.05, remaining) if preview else remaining)
                    break
                except subprocess.TimeoutExpired as pending:
                    if not preview or time.monotonic() >= deadline:
                        raise
                    line, sep, _ = (pending.output or b'').partition(b'\n')
                    if sep:
                        first = json.loads(line)
                        if 'preview' in first:
                            preview(first['preview'])
                        output, log = proc.communicate(timeout=max(0, deadline - time.monotonic()))
                        break
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            proc.communicate()
            raise RuntimeError('The source timed out. Try again.')
        except Exception:
            if proc.poll() is None:
                os.killpg(proc.pid, signal.SIGKILL)
            proc.communicate()
            raise
    if proc.returncode:
        # Keep private diagnostics off the public response.
        print(args[0], proc.returncode, log[-500:].decode(errors='replace'), flush=True)
        raise RuntimeError('The server could not fetch this content. Try again.')
    return json.loads(output.splitlines()[-1] if preview else output)


def merge_post(thread, hint=None, detail=False):
    key = thread['id']
    if not POST.fullmatch(key):
        raise ValueError()
    path = CACHE / (key + '.json')
    item = read(path, {})
    for field in ('id', 'subreddit', 'title', 'flair', 'comment_count', 'permalink', 'link_url', 'source'):
        if thread.get(field) is not None:
            item[field] = thread[field]
    if hint:
        item['hint'] = hint['kind']
    if detail or not item.get('opened'):
        item['body'] = thread.get('body', '')
    if detail:
        # A ranking can omit previously captured branches, even with no change in count.
        comments = {row['id']: row for row in item.get('comments', [])}
        comments.update((row['id'], row) for row in thread.get('comments', []))
        item.update(opened=int(time.time()), comments=list(comments.values()))
    publish(path, item)
    return item


def asset_copy(key, asset):
    source = DATA / 'media' / key / asset['name']
    if source.resolve().parent != (DATA / 'media' / key).resolve() or source.is_symlink() or not source.is_file():
        raise ValueError()
    with source.open('rb') as f:
        digest = hashlib.file_digest(f, 'sha256').hexdigest()[:24]
    name = key + '-' + digest + source.suffix.lower()
    if not ASSET.fullmatch(name):
        raise RuntimeError('Unsupported file format.')
    dest = CACHE / name
    if not dest.exists():
        shutil.copyfile(source, CACHE / '.asset')
        os.replace(CACHE / '.asset', dest)
    return dict(name=name, kind=asset['kind'], size=dest.stat().st_size)


def listing_rows(snap):
    rows = []
    for t in snap['threads']:
        item = merge_post(t, snap.get('media_hints', {}).get(t['id']))
        row = {k: item[k] for k in ('id', 'subreddit', 'title', 'flair', 'hint', 'comment_count',
                                    'link_url', 'permalink', 'opened', 'assets') if k in item}
        row['excerpt'] = item.get('body', '')[:240]
        rows.append(row)
    return rows


def fetch(req, job=None):
    if shutil.disk_usage(CACHE).free < 2 * 1024**3:
        raise RuntimeError('Server storage is low.')
    action, key = req['action'], req['target']
    index = read(INDEX, {'feeds': [], 'recent': []})
    if action in ('feed', 'search'):
        if action == 'feed':
            slug = feed_slug(req)

            def first_page(page):
                # Never replace the durable feed or index with a partial ranking.
                rows = listing_rows(page)
                publish(job.with_suffix('.preview'), dict(req, slug=slug, rows=rows, partial=True))

            cold = job and req['pages'] > 1 and not (CACHE / ('feed-' + slug + '.json')).exists()
            snap = cli('fetch-reddit', key, '--sort', req['sort'], '--period', req['period'],
                       '--pages', str(req['pages']), preview=first_page if cold else None)['result']
        else:
            args = ['--subreddit', req['sub']] if req['sub'] else []
            snap = cli('search-reddit', key, '--sort', req['sort'], *args)['result']
            slug = 'q-' + hashlib.sha256(json.dumps(req, sort_keys=True).encode()).hexdigest()[:16]
        rows = listing_rows(snap)
        if not rows:
            raise RuntimeError('No posts returned. Previous results were kept.')
        observe(rows)
        feed = dict(req, slug=slug, updated=int(time.time()), count=len(rows))
        publish(CACHE / ('feed-' + slug + '.json'), dict(feed, rows=rows))
        index['feeds'] = ([feed] + [f for f in index['feeds'] if f['slug'] != slug])[:36]
        publish(INDEX, index)
        return 'feed-' + slug
    path = CACHE / (key + '.json')
    item = read(path)
    if not item:
        raise RuntimeError('Refresh the feed to load this post.')
    if action == 'open' and item.get('opened'):
        return key
    if action in ('open', 'post', 'more', 'expand'):
        url = urljoin('https://www.reddit.com', item['permalink'])
        if urlsplit(url).hostname != 'www.reddit.com' or urlsplit(url).scheme != 'https':
            raise ValueError()
        if action == 'post':
            args = ['fetch-comments', url, '--sort', 'new', '--branches', '0']
        elif action == 'more':
            args = ['fetch-comments', url, '--branches', '6']
        elif action == 'expand':
            # One ranking per job lets a new foreground open run between
            # passes. An offline request can also inspect individual branches.
            args = ['fetch-comments', url, '--sort', req['sort'], '--branches',
                    '6' if req.get('deep') else '0']
        else:
            args = ['fetch-post', url]
        result = cli(*args)['result']
        t = next(t for t in result['threads'] if t['id'] == key)
        item = merge_post(t, result.get('media_hints', {}).get(key), True)
        if action == 'more' or (action == 'expand' and req['sort'] == 'best'):
            item['expanded'] = int(time.time())
            if action == 'more' or req.get('deep'):
                item['deep_checked'] = item['expanded']
            publish(path, item)
        observe([item])
    elif action == 'media':
        if item.get('assets') and all((CACHE / a['name']).is_file() for a in item['assets']):
            return key
        assets = cli('media', 'fetch', key)['assets']
        if not assets:
            raise RuntimeError('No downloadable media found.')
        item['assets'] = [asset_copy(key, a) for a in assets]
        publish(path, item)
    elif action == 'article':
        url = item.get('link_url', '')
        if not url.startswith('https://'):
            raise RuntimeError('No article link.')
        saved = cli('library', 'save-url', url, 'article', 'Articles')['saved']
        article = cli('read', saved)
        item['article'] = dict(title=article['title'], body=article['body'])
        publish(path, item)
    recent = {k: item[k] for k in ('id', 'subreddit', 'title')}
    index['recent'] = ([recent] + [row for row in index['recent'] if row['id'] != key])[:100]
    publish(INDEX, index)
    return key


def work():
    # Reconsider the queue after each CLI call. Give interactive requests
    # priority over bulk downloads, with a bounded head start to prevent starvation.
    def rank(path):
        queued = path.stat().st_mtime
        try:
            action = validate(read(path))['action']
        except (ValueError, KeyError, TypeError):
            return queued
        return queued + {'open': 0, 'media': 15, 'article': 15, 'more': 15, 'expand': 15}.get(action, 5)

    while True:
        path = min((p for p in QUEUE.glob('*.job') if JOB.fullmatch(p.stem)), key=rank, default=None)
        if not path:
            break
        try:
            result = {'key': fetch(validate(read(path)), path)}
        except Exception as exc:
            print('Job failed:', type(exc).__name__, str(exc)[:150], flush=True)
            result = {'error': str(exc) if isinstance(exc, RuntimeError) else 'Could not load content. Retry the request.'}
        publish(path.with_suffix('.done'), result)
        path.with_suffix('.preview').unlink(missing_ok=True)
        path.unlink(missing_ok=True)


def cleanup():
    for path in QUEUE.glob('*.done'):
        if path.stat().st_mtime < time.time() - 1800:
            path.unlink(missing_ok=True)


if __name__ == '__main__':
    seed_directory()
    check_at = 0
    while True:
        work()
        if time.monotonic() >= check_at:
            check_at = time.monotonic() + 60
            try:
                cleanup()
                discover(int(time.time()))
            except Exception as exc:
                print('Community discovery failed:', type(exc).__name__, flush=True)
        time.sleep(0.03)
