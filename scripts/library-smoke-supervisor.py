#!/usr/bin/env python3
"""Own the display, WebDrivers and development profiles for library-smoke."""
import contextlib
import http.client
import json
import os
import pathlib
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parents[1]


def owned_ports(process_group):
    inodes = set()
    for child in pathlib.Path('/proc').iterdir():
        if not child.name.isdecimal():
            continue
        try:
            if os.getpgid(int(child.name)) != process_group:
                continue
            for fd in (child / 'fd').iterdir():
                try:
                    target = os.readlink(fd)
                except OSError:
                    continue
                if target.startswith('socket:['):
                    inodes.add(target[8:-1])
        except OSError:
            continue
    ports = set()
    for filename in ('tcp', 'tcp6'):
        table = pathlib.Path('/proc/net') / filename
        if not table.exists():
            continue
        for record in table.read_text().splitlines()[1:]:
            fields = record.split()
            if fields[3] == '0A' and fields[9] in inodes:
                ports.add(int(fields[1].rsplit(':', 1)[1], 16))
    return ports


class StartupCancelled(Exception):
    pass


@contextlib.contextmanager
def status_deadline(seconds):
    # This standalone Linux supervisor owns ITIMER_REAL. A socket timeout
    # alone cannot bound the time to read a slowly trickling response.
    def expired(_signal, _frame):
        raise TimeoutError('WebDriver status deadline exceeded')

    previous = signal.signal(signal.SIGALRM, expired)
    try:
        signal.setitimer(signal.ITIMER_REAL, seconds)
        yield
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, previous)


def start_driver(env, child, ports, cancellation):
    if cancellation.exists():
        raise StartupCancelled
    url = f'http://127.0.0.1:{ports[0]}'
    process = child(['tauri-driver', '--port', str(ports[0]), '--native-port', str(ports[1])], env)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if cancellation.exists():
            raise StartupCancelled
        if process.poll() is not None:
            break
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            break
        try:
            with status_deadline(min(1, remaining)), opener.open(url + '/status', timeout=1) as response:
                try:
                    payload = json.load(response) if response.status == 200 else None
                except RecursionError:
                    payload = None
                value = payload.get('value') if isinstance(payload, dict) else None
                ready = isinstance(value, dict) and value.get('ready') is True
        except (OSError, ValueError, http.client.HTTPException):
            ready = False
        if cancellation.exists():
            raise StartupCancelled
        if ready and process.poll() is None and set(ports) <= owned_ports(process.pid):
            return url
        time.sleep(.1)
    raise RuntimeError(f'Owned tauri-driver not ready at {url}')


def allocate_ports():
    with contextlib.ExitStack() as stack:
        sockets = [stack.enter_context(socket.socket()) for _ in range(4)]
        for sock in sockets:
            sock.bind(('127.0.0.1', 0))
        return [sock.getsockname()[1] for sock in sockets]


def stop(process):
    for sig, grace in ((signal.SIGTERM, 3), (signal.SIGKILL, 2)):
        try:
            os.killpg(process.pid, sig)
        except ProcessLookupError:
            break
        deadline = time.monotonic() + grace
        while time.monotonic() < deadline:
            process.poll()
            try:
                os.killpg(process.pid, 0)
            except ProcessLookupError:
                break
            time.sleep(.05)
        else:
            continue
        break
    process.wait(timeout=2)


def wait_for_journey(process, cancellation):
    deadline = time.monotonic() + 300
    while True:
        if cancellation.exists():
            if process.poll() is None:
                process.send_signal(signal.SIGINT)
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    pass  # The exit stack terminates any remaining process group.
            return 130
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise subprocess.TimeoutExpired(process.args, 300)
        try:
            return process.wait(timeout=min(remaining, .2))
        except subprocess.TimeoutExpired:
            pass


def main():
    for name in ('xvfb-run', 'Xvfb', 'dbus-run-session', 'tauri-driver', 'xdotool'):
        if not shutil.which(name):
            raise SystemExit(f'Missing native smoke prerequisite: {name}')
    subprocess.run([sys.executable, '-c', 'import gi; gi.require_version("Gdk", "3.0"); from gi.repository import Gdk'], check=True)
    if sys.argv[1:] != ['--inside-display']:
        return subprocess.call(['dbus-run-session', '--', 'xvfb-run', '-a', sys.executable,
                                __file__, '--inside-display'])
    run_dir = pathlib.Path(os.environ['HRUNGNIR_LIBRARY_RUN_DIR'])
    # Only the outer guard removes scratch after confirmed namespace exit.
    work = pathlib.Path(tempfile.mkdtemp(prefix='xdg-', dir=run_dir / 'profiles'))
    with contextlib.ExitStack() as stack:
        def child(command, env):
            process = subprocess.Popen(command, env=env, start_new_session=True)
            stack.callback(stop, process)
            return process

        ports = allocate_ports()
        base_env = {k: v for k, v in os.environ.items() if not k.lower().endswith('_proxy')}
        cancellation = run_dir / '.cancelled'
        profiles = []
        for offset, label in enumerate(('source', 'restored')):
            env = dict(base_env)
            for variable in ('XDG_DATA_HOME', 'XDG_CACHE_HOME', 'XDG_CONFIG_HOME', 'XDG_STATE_HOME', 'XDG_RUNTIME_DIR'):
                directory = work / label / variable
                directory.mkdir(mode=0o700, parents=True)
                env[variable] = str(directory)
            try:
                profiles.append((start_driver(env, child, ports[2*offset:2*offset+2], cancellation), env))
            except StartupCancelled:
                return 130
        (source_url, env), (cold_url, cold_env) = profiles
        env.update(WEBDRIVER_URL=source_url, HRUNGNIR_LIBRARY_SECOND_WEBDRIVER_URL=cold_url,
                   HRUNGNIR_LIBRARY_SECOND_XDG_DATA_HOME=cold_env['XDG_DATA_HOME'],
                   HRUNGNIR_LIBRARY_DEV_PROFILE='1')
        if cancellation.exists():
            return 130
        return wait_for_journey(child([sys.executable, str(ROOT / 'scripts/library-smoke.py')], env), cancellation)


if __name__ == '__main__':
    raise SystemExit(main())
