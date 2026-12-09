"""Exercise the shipped preview shell in a real, top-level Chromium page."""
from hashlib import sha256
import json
import re
import time

from serve import (MEDIA_URL, POST_TITLE, PREVIEW_SESSION,
                   PREVIEW_TOKEN, PROBE_PAGE, PWA_ROOT, SECOND_TITLE, SHELL_ROUTES,
                   WORKER_URL)


CACHE_PREFIX = "hrungnir-pwa-shell-v"
STALE_CACHE = CACHE_PREFIX + "0"
OTHER_CACHE = "hrungnir-pwa-unrelated"
OTHER_KEY = "/__reader_ux_unrelated"
OTHER_BODY = "Unrelated CacheStorage entry must survive"
REQUIRED_SHELL = {"/", "/app.js"}


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def until(cdp, description, predicate):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        # Do not mask evaluation errors as timeouts.
        if result := predicate():
            return result
        time.sleep(0.05)
    raise TimeoutError(f"timed out waiting for {description}")


def wait_js(cdp, description, expression):
    return until(cdp, description, lambda: cdp.evaluate(expression))


def load(cdp, url, *, reload=False, offline=False, status=200):
    def main_frame():
        return cdp.command("Page.getFrameTree")["frameTree"]["frame"]

    old_loader = main_frame().get("loaderId")
    if reload:
        cdp.command("Page.reload")  # normal reload, not a bypass-cache hard reload
    else:
        result = cdp.command("Page.navigate", {"url": url})
        require(not result.get("errorText"), f"navigation failed: {result.get('errorText')}")

    def loaded_document():
        frame = main_frame()
        loader = frame["loaderId"]
        if loader == old_loader or loader not in cdp.loaded_documents:
            return None
        require(not frame.get("unreachableUrl"), "Chromium loaded a network error document")
        event = cdp.document_responses.get(loader)
        return (frame, event) if event else None

    frame, event = until(cdp, "a new top-level document and its response", loaded_document)
    # The app removes the one-time token fragment on startup.
    require(frame["url"].split("#", 1)[0] == url.split("#", 1)[0], "unexpected top-level document URL")
    response = event["response"]
    require(response["status"] == status, f"expected HTTP {status}, got {response['status']}")
    if offline:
        require(response.get("fromServiceWorker") is True, "offline document was not served by the service worker")
    return event["requestId"]


def seed_cache_controls(cdp):
    return cdp.evaluate(f"""(async () => {{
        if ((await caches.keys()).length) throw new Error('preview origin must start with empty CacheStorage');
        await (await caches.open({json.dumps(STALE_CACHE)})).put('/', new Response(
            '<!doctype html><title>Reader UX stale shell</title>', {{headers: {{'Content-Type': 'text/html'}}}}));
        const other = await caches.open({json.dumps(OTHER_CACHE)});
        await other.put({json.dumps(OTHER_KEY)}, new Response({json.dumps(OTHER_BODY)}));
        const previous = await caches.match('/', {{cacheName: {json.dumps(STALE_CACHE)}}});
        return (await previous.text()).includes('Reader UX stale shell');
    }})()""")


def verify_caches(cdp, url, expected_shell):
    # Check every cache on the isolated preview origin. Compare body hashes as
    # well as keys to catch private responses stored under static asset URLs.
    # Report only metadata and hashes, not response bytes or header values.
    inspect = """async (credentials) => {
        const snapshot = [];
        for (const name of await caches.keys()) {
            const cache = await caches.open(name);
            const entries = [];
            for (const request of await cache.keys()) {
                const response = await cache.match(request);
                const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', await response.arrayBuffer()));
                const headerValues = [...request.headers.values(), ...response.headers.values()];
                const hasCredentials = request.headers.has('authorization') || request.headers.has('cookie') ||
                    response.headers.has('set-cookie') ||
                    [request.url, response.url, ...headerValues].some(value =>
                        credentials.some(secret => value.includes(secret)));
                entries.push({url: request.url, method: request.method, hasCredentials,
                    status: response.status, type: response.headers.get('content-type'),
                    sha256: Array.from(digest, b => b.toString(16).padStart(2, '0')).join('')});
            }
            snapshot.push({name, entries});
        }
        return snapshot;
    }"""
    snapshot = cdp.evaluate(f"({inspect})({json.dumps([PREVIEW_TOKEN, PREVIEW_SESSION])})")
    caches = {cache["name"]: cache["entries"] for cache in snapshot}
    require(STALE_CACHE not in caches, "activation did not remove the stale versioned shell cache")
    sentinel = {"url": url.rstrip("/") + OTHER_KEY, "method": "GET", "hasCredentials": False,
                "status": 200, "type": "text/plain;charset=UTF-8",
                "sha256": sha256(OTHER_BODY.encode()).hexdigest()}
    require(caches.pop(OTHER_CACHE, None) == [sentinel], "activation changed or removed an unrelated cache entry")
    require(len(caches) == 1, f"expected one current shell cache, found {len(caches)} non-sentinel caches")
    name, entries = next(iter(caches.items()))
    require(re.fullmatch(re.escape(CACHE_PREFIX) + r"[1-9][0-9]*", name), "current shell cache is not versioned")
    seen = set()
    for entry in entries:
        require(entry["url"] in expected_shell, "shell cache contains a non-allowlisted request URL")
        kind, digest = expected_shell[entry["url"]]
        require(entry["method"] == "GET" and not entry["hasCredentials"] and entry["status"] == 200
                and entry["type"] == kind and entry["sha256"] == digest,
                "shell cache contains something other than the shipped static response")
        seen.add(entry["url"])
    require({url.rstrip("/") + route for route in REQUIRED_SHELL} == seen, "current shell cache is missing required assets")
    return name


def verify_fetch_passthrough(cdp, url, worker_source):
    # Call the shipped listener directly: a network request could succeed even
    # if the listener threw before calling respondWith.
    cdp.evaluate(f"""(() => {{
        const origin = {json.dumps(url.rstrip('/'))};
        const fetch = async () => undefined;  // Keep the probe network-free even if intercepted.
        let onFetch;
        ((self) => {{
            {worker_source}
        }})({{location: {{origin}}, addEventListener(type, listener) {{
            if (type === 'fetch') onFetch = listener;
        }}}});
        for (const [path, mode, destination] of [
            ['//:invalid', 'navigate', 'document'],
            ['/?', 'navigate', 'document'],
            ['/app.js?', 'cors', 'script'],
        ]) {{
            onFetch({{
                request: {{url: origin + path, method: 'GET', headers: new Headers(), mode, destination}},
                respondWith() {{ throw new Error('Unexpected shell interception: ' + path); }},
            }});
        }}
    }})()""")


def check_pwa_shell(cdp, url, stop_server, fail_shell):
    worker_path = PWA_ROOT / WORKER_URL.lstrip("/")
    require(worker_path.is_file(), f"missing production reader/pwa{WORKER_URL}")
    expected_shell = {}
    for route, (file, kind) in SHELL_ROUTES.items():
        source = PWA_ROOT / file
        if source.is_file():
            expected_shell[url.rstrip("/") + route] = (kind, sha256(source.read_bytes()).hexdigest())
        else:
            require(route not in REQUIRED_SHELL, f"missing production reader/pwa/{file}")

    cdp.command("Page.enable")
    cdp.command("Page.bringToFront")
    cdp.command("Page.setLifecycleEventsEnabled", {"enabled": True})
    cdp.command("Runtime.enable")
    cdp.command("Network.enable", {"maxTotalBufferSize": 2_000_000, "maxResourceBufferSize": 500_000})
    cdp.command("Network.setCacheDisabled", {"cacheDisabled": True})
    verify_fetch_passthrough(cdp, url, worker_path.read_text(encoding="utf-8"))
    load(cdp, url.rstrip("/") + PROBE_PAGE)
    require(seed_cache_controls(cdp), "failed to seed the real stale shell cache")
    load(cdp, url)  # App, not harness, registers the production worker.
    registration = f"navigator.serviceWorker.getRegistration({json.dumps(url)})"
    wait_js(cdp, "the production preview worker to activate", f"""(async () => {{
        const registration = await {registration};
        return registration?.scope === {json.dumps(url)} && registration.active?.state === 'activated'
            && registration.active.scriptURL === {json.dumps(url.rstrip('/') + WORKER_URL)};
    }})()""")
    cache_name = verify_caches(cdp, url, expected_shell)
    print(f"pwa-shell: activated {cache_name}, removed stale shell and preserved unrelated cache", flush=True)

    # Navigate away first so opening the public link reloads the document;
    # merely changing the fragment on / would not trigger session redemption.
    load(cdp, url.rstrip("/") + PROBE_PAGE)
    load(cdp, url + "#t=" + PREVIEW_TOKEN)
    worker = json.dumps(url.rstrip("/") + WORKER_URL)
    wait_js(cdp, "worker control of the authenticated preview",
            f"navigator.serviceWorker.controller?.scriptURL === {worker} && !location.hash")
    library_visible = "document.querySelector('#library')?.checkVisibility({visibilityProperty: true})"
    titles = (f"({library_visible}) && {json.dumps([POST_TITLE, SECOND_TITLE])}.every("
              "title => document.querySelector('#library').innerText.includes(title))")
    wait_js(cdp, "both authenticated saved Library items", titles)
    # Exercise a successful media request under worker control, rather than
    # inferring media exclusion from a cache scan on an unexercised route.
    require(cdp.evaluate(f"""new Promise(resolve => {{
        const image = new Image();
        image.onload = () => resolve(true);
        image.onerror = () => resolve(false);
        image.src = {json.dumps(MEDIA_URL)};
    }})"""), "controlled preview could not load fixture media")
    require(verify_caches(cdp, url, expected_shell) == cache_name, "current shell version changed during online use")
    print("pwa-shell: authenticated Library seeded and media fetched; only shell assets cached", flush=True)

    fail_shell.set()
    try:
        load(cdp, url, reload=True, status=503)
        require(cdp.evaluate("document.title === 'Preview temporarily unavailable'"),
                "the cached shell masked the live error document")
    finally:
        fail_shell.clear()
    load(cdp, url, reload=True)
    wait_js(cdp, "worker still controls the preview after the live error",
            f"navigator.serviceWorker.controller?.scriptURL === {worker}")
    print("pwa-shell: live HTTP 503 passed through instead of the cached shell", flush=True)

    cdp.command("Network.emulateNetworkConditions", {
        "offline": True, "latency": 0, "downloadThroughput": 0, "uploadThroughput": 0,
    })
    stop_server()  # Also disconnect fetches initiated from the worker target.
    wait_js(cdp, "Chromium to report offline", "navigator.onLine === false")
    load(cdp, url, reload=True, offline=True)
    wait_js(cdp, "bootstrapped shell and a clear offline message", """(() => {
        const status = document.querySelector('#status');
        return status?.checkVisibility() && status.innerText.includes('needs a live connection') &&
            !document.querySelector('#library li') && navigator.serviceWorker.controller !== null;
    })()""")
    require(not cdp.evaluate("fetch('/api/library').then(() => true, () => false)"),
            "offline Library request unexpectedly returned a response")
    require(verify_caches(cdp, url, expected_shell) == cache_name, "current shell version unexpectedly changed while offline")
    require(not cdp.page_errors, "unexpected browser exceptions")
    print("pwa-shell: real worker reloaded and bootstrapped the offline shell; Library remained unavailable", flush=True)
