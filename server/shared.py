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
            return dict(action=action, target=target, sort=sort, pages=pages)
    if action in ('post', 'more', 'media', 'article') and POST.fullmatch(target):
        return dict(action=action, target=target)
    if action == 'search' and 1 < len(target) <= 100 and target.isprintable() and not target.startswith('-'):
        return dict(action=action, target=target)
    raise ValueError()


def read(path, default=None):
    if not path.exists():
        return default
    return json.loads(path.read_bytes())


def publish(path, value):
    with tempfile.NamedTemporaryFile('w', dir=path.parent, delete=False) as f:
        json.dump(value, f, separators=(',', ':'), ensure_ascii=False)
    os.replace(f.name, path)
