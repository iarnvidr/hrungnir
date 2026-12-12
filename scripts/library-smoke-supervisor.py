#!/usr/bin/env python3
"""Own the display, WebDrivers and development profiles for library-smoke."""
import contextlib
import os
import pathlib
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parents[1]


def start_driver(env, child, ports):
    url = f'http://127.0.0.1:{ports[0]}'
    process = child(['tauri-driver', '--port', str(ports[0]), '--native-port', str(ports[1])], env)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if process.poll() is not None:
            break
        try:
            with opener.open(url + '/status', timeout=1) as response:
                if response.status == 200 and process.poll() is None:
                    return url
        except (OSError, urllib.error.URLError):
            time.sleep(.1)
    raise RuntimeError(f'Owned tauri-driver not ready at {url}')


def allocate_ports():
    with contextlib.ExitStack() as stack:
        sockets = [stack.enter_context(socket.socket()) for _ in range(4)]
        for sock in sockets:
            sock.bind(('127.0.0.1', 0))
        return [sock.getsockname()[1] for sock in sockets]


def stop(process):
    if process.poll() is None:
        process.terminate()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


def main():
    for name in ('xvfb-run', 'Xvfb', 'dbus-run-session', 'tauri-driver', 'xdotool'):
        if not shutil.which(name):
            raise SystemExit(f'Missing native smoke prerequisite: {name}')
    if sys.argv[1:] != ['--inside-display']:
        return subprocess.call(['dbus-run-session', '--', 'xvfb-run', '-a', sys.executable,
                                __file__, '--inside-display'])
    (ROOT / 'var').mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='library-profiles-', dir=ROOT / 'var') as work, contextlib.ExitStack() as stack:
        def child(command, env):
            process = subprocess.Popen(command, env=env)
            stack.callback(stop, process)
            return process

        ports = allocate_ports()
        base_env = {k: v for k, v in os.environ.items() if not k.lower().endswith('_proxy')}
        profiles = []
        for offset, label in enumerate(('source', 'restored')):
            env = dict(base_env)
            for variable in ('XDG_DATA_HOME', 'XDG_CACHE_HOME', 'XDG_CONFIG_HOME', 'XDG_STATE_HOME', 'XDG_RUNTIME_DIR'):
                directory = pathlib.Path(work) / label / variable
                directory.mkdir(mode=0o700, parents=True)
                env[variable] = str(directory)
            profiles.append((start_driver(env, child, ports[2*offset:2*offset+2]), env))
        (source_url, env), (cold_url, cold_env) = profiles
        env.update(WEBDRIVER_URL=source_url, HRUNGNIR_LIBRARY_SECOND_WEBDRIVER_URL=cold_url,
                   HRUNGNIR_LIBRARY_SECOND_XDG_DATA_HOME=cold_env['XDG_DATA_HOME'],
                   HRUNGNIR_LIBRARY_DEV_PROFILE='1')
        return subprocess.call([sys.executable, str(ROOT / 'scripts/library-smoke.py')], env=env, timeout=300)


if __name__ == '__main__':
    raise SystemExit(main())
