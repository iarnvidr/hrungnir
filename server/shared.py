"""Small, bounded protocol between the networkless reader and the CLI worker."""
import json
import os
from pathlib import Path
import re
import tempfile

CACHE = Path('/cache')
QUEUE = Path('/queue')
POST = re.compile(r't3_[a-z0-9]{2,16}')
SUB = re.compile(r'[a-z0-9_]{2,21}')
JOB = re.compile(r'[0-9a-f]{24}')
ASSET = re.compile(r't3_[a-z0-9]{2,16}-[0-9a-f]{24}\.(mp4|webm|mp3|m4a|ogg|jpg|jpeg|png|gif|webp|avif)')


def validate(req):
    if not isinstance(req, dict):
        raise ValueError()
    action, target = req['action'], req['target']
    if not isinstance(target, str):
        raise ValueError()
    if action == 'feed' and SUB.fullmatch(target):
        sort, pages = req.get('sort', 'hot'), req.get('pages', 2)
        if sort in ('new', 'hot', 'top', 'rising') and type(pages) is int and 1 <= pages <= 5:
            period = req.get('period', 'day') if sort == 'top' else 'day'
            if period in ('hour', 'day', 'week', 'month', 'year', 'all'):
                return dict(action=action, target=target, sort=sort, pages=pages, period=period)
    if action == 'expand' and POST.fullmatch(target) and req.get('sort') in ('new', 'top', 'old', 'controversial', 'best'):
        result = dict(action=action, target=target, sort=req['sort'])
        if req.get('deep') is True and req['sort'] == 'best':
            result['deep'] = True
        return result
    if action in ('open', 'post', 'more', 'media', 'article', 'unsave') and POST.fullmatch(target):
        return dict(action=action, target=target)
    if action == 'save' and POST.fullmatch(target):
        collection = req.get('collection', 'Reading')
        if isinstance(collection, str) and collection.strip() and len(collection) <= 64 and collection.isprintable():
            return dict(action=action, target=target, collection=collection.strip())
    if action == 'search' and 1 < len(target) <= 100 and target.isprintable() and not target.startswith('-'):
        sub, sort = req.get('sub', ''), req.get('sort', 'relevance')
        if isinstance(sub, str) and (not sub or SUB.fullmatch(sub)) and sort in ('relevance', 'new', 'top', 'comments'):
            return dict(action=action, target=target, sub=sub, sort=sort)
    raise ValueError()


def feed_slug(req):
    slug = req['target'] + '-' + req['sort']
    return slug if req['period'] == 'day' else slug + '-' + req['period']


def read(path, default=None):
    try:
        return json.loads(path.read_bytes())
    except FileNotFoundError:
        return default


def publish(path, value):
    with tempfile.NamedTemporaryFile('w', dir=path.parent, delete=False) as f:
        json.dump(value, f, separators=(',', ':'), ensure_ascii=False)
    os.replace(f.name, path)
