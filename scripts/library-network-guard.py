#!/usr/bin/env python3
"""Run the Linux native library smoke in a private loopback-only namespace.

Requires permission to create a network namespace, iproute2 and strace. This
checks attempted IP destinations in the traced process tree, not just traffic
that reached a server. It does not monitor host services reached through Unix
sockets; run in a disposable Linux environment without host service mounts.
"""
import ipaddress
import json
import os
import pathlib
import re
import socket
import signal
import subprocess
import sys
import tempfile

SYSCALLS = 'connect,sendto,sendmsg,sendmmsg'
CALL = re.compile(r'^\s*(\d+\s+)?(connect|sendto|sendmsg|sendmmsg)\(')
RESUMED = re.compile(r'^\s*(\d+\s+)?<\.\.\. (\w+) resumed>(.*)$')
QUOTED = re.compile(r'"(?:[^"\\]|\\.)*"')
SOCKADDR = re.compile(r'\{sa_family=(AF_\w+)([^{}]*)\}')
IP = re.compile(r'sin_addr=inet_addr\(("[0-9.]+")\)|inet_pton\(AF_INET6, ("[0-9A-Fa-f:.]+")(?:, &sin6_addr)?\)')


def check_trace(text):
    pending = {}
    loopback = 0
    for line in text.splitlines():
        resumed = RESUMED.match(line)
        if resumed:
            pid, name, suffix = resumed.groups()
            head = pending.pop((pid and pid.strip(), name), None)
            if head is None:
                raise ValueError('Unmatched resumed network syscall')
            line = head + suffix
        call = CALL.match(line)
        if not call:
            continue
        pid, name = call.groups()
        if line.endswith('<unfinished ...>'):
            key = (pid and pid.strip(), name)
            if key in pending:
                raise ValueError('Duplicate unfinished network syscall')
            pending[key] = line.removesuffix('<unfinished ...>')
            continue
        # Match the outer argument list without interpreting quoted payloads.
        unquoted = QUOTED.sub('', line)
        if '"' in unquoted:
            raise ValueError('Unterminated quoted network syscall payload')
        depth = 1
        tail = None
        for token in re.finditer(r'[()]', unquoted[call.end():]):
            depth += 1 if token[0] == '(' else -1
            if not depth:
                tail = unquoted[call.end() + token.end():]
                break
        if tail is None or not re.match(r'\s+=\s+(?:-?\d+|\?)(?:\s|$)', tail):
            raise ValueError('Truncated network syscall record')
        # Keep only address literals when removing quoted syscall payloads.
        structural = QUOTED.sub(lambda match: match[0] if re.fullmatch(r'"[0-9A-Fa-f:.]+"', match[0]) else '""', line)
        addresses = list(SOCKADDR.finditer(structural))
        if structural.count('sa_family=') != len(addresses) or re.search(r'(?:\[|,)\s*\.\.\.(?:,|\])', structural):
            raise ValueError('Incomplete network syscall record')
        if name in ('sendmsg', 'sendmmsg'):
            destinations = re.findall(r'msg_name=(NULL|\{sa_family=\w+[^{}]*\})(?=,|\})', structural)
            count = re.search(r'\],\s*(\d+),[^)]*\)\s+=', structural) if name == 'sendmmsg' else None
            expected = 1 if name == 'sendmsg' else int(count[1]) if count else -1
            if len(destinations) != expected or structural.count('msg_name=') != expected:
                raise ValueError('Incomplete network message destinations')
        elif not addresses and not (name == 'sendto' and re.search(r', NULL, 0\)\s+=', structural)):
            raise ValueError('Undecoded network destination')
        for item in addresses:
            family, fields = item.groups()
            if family in ('AF_UNIX', 'AF_LOCAL', 'AF_UNSPEC', 'AF_NETLINK'):
                continue
            match = IP.search(fields)
            if family not in ('AF_INET', 'AF_INET6') or not match:
                raise ValueError(f'Unrecognized socket destination: {family}')
            address = ipaddress.ip_address((match[1] or match[2]).strip('"'))
            if address.version != (4 if family == 'AF_INET' else 6):
                raise ValueError('Socket address family mismatch')
            if not (getattr(address, 'ipv4_mapped', None) or address).is_loopback:
                raise ValueError(f'Non-loopback destination: {address}')
            loopback += 1
    if pending:
        raise ValueError('Incomplete network trace')
    if not loopback:
        raise ValueError('Network trace has no classified loopback destinations')


def trace(directory, command, env=None):
    log = directory / 'network.trace'
    result = subprocess.run(['strace', '-f', '-qq', '-v', '-s', '128', '-e', f'trace={SYSCALLS}',
                             '-o', str(log), *command], env=env, timeout=450)
    with log.open(newline="") as records:
        text = records.read()
    if not text.strip():
        raise ValueError('Network trace is empty')
    if not text.endswith('\n'):
        raise ValueError('Network trace ends with a partial record')
    return result.returncode, text


def controls(directory):
    code = '''import socket
import signal, sys
for family, kind, address in [(socket.AF_INET, socket.SOCK_STREAM, sys.argv[1]),
                              (socket.AF_INET6, socket.SOCK_DGRAM, sys.argv[2])]:
    with socket.socket(family, kind) as sock:
        try:
            if kind == socket.SOCK_STREAM:
                sock.connect((address, 9))
            else:
                sock.sendto(b"probe", (address, 9))
        except OSError:
            pass
'''
    def probe(v4, v6):
        status, output = trace(directory, [sys.executable, '-c', code, v4, v6])
        if status or 'sa_family=AF_INET,' not in output or 'sa_family=AF_INET6,' not in output:
            raise ValueError('Trace probes did not cover IPv4 and IPv6')
        return output

    check_trace(probe('127.0.0.1', '::1'))
    for v4, v6, expected in [('192.0.2.1', '::1', '192.0.2.1'), ('127.0.0.1', '2001:db8::1', '2001:db8::1')]:
        try:
            check_trace(probe(v4, v6))
        except ValueError as error:
            if str(error) == f'Non-loopback destination: {expected}':
                continue
            raise
        raise ValueError(f'Network monitor missed probe for {expected}')


def main():
    namespace = os.readlink('/proc/self/ns/net')
    if sys.argv[1:] != ['--inside-namespace']:
        if sys.argv[1:]:
            raise SystemExit('Usage: python3 scripts/library-network-guard.py')
        cancelled = False
        committing = False

        def cancel(_signum, _frame):
            nonlocal cancelled
            if not committing:
                cancelled = True

        output_root = pathlib.Path(__file__).resolve().parents[1] / 'var/library-smoke'
        output_root.mkdir(parents=True, exist_ok=True)
        directory = pathlib.Path(tempfile.mkdtemp(prefix='guarded-', dir=output_root))
        signal.signal(signal.SIGTERM, cancel)
        signal.signal(signal.SIGINT, cancel)
        worker = None
        try:
            worker = subprocess.Popen(['unshare', '--user', '--map-root-user', '--net', '--pid',
                                       '--fork', '--kill-child', '--mount-proc', '--',
                                       sys.executable, __file__, '--inside-namespace'],
                                      start_new_session=True, env={**os.environ, 'HRUNGNIR_LIBRARY_PARENT_NETNS': namespace,
                                           'HRUNGNIR_LIBRARY_RUN_DIR': str(directory)})
            while not cancelled:
                try:
                    status = worker.wait(timeout=.2)
                    break
                except subprocess.TimeoutExpired:
                    pass
            # Cancellation is ordered by Python handler execution: handlers
            # run before this transition can veto publication; later ones cannot.
            committing = True
            if cancelled:
                return 130
            if status:
                return status
        finally:
            signal.signal(signal.SIGTERM, signal.SIG_IGN)
            signal.signal(signal.SIGINT, signal.SIG_IGN)
            if worker is not None and worker.poll() is None and cancelled:
                # The supervisor polls this private file and interrupts the journey
                # while its WebDrivers are still alive. The namespace is the fallback.
                try:
                    (directory / '.cancelled').touch()
                    worker.wait(timeout=10)
                except (OSError, subprocess.TimeoutExpired):
                    pass
            if worker is not None and worker.poll() is None:
                worker.terminate()
                try:
                    worker.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    worker.kill()
                    worker.wait()
            if not committing or cancelled or status != 0:
                (directory / '.result.tmp').unlink(missing_ok=True)
        # Publish last, after all fallible cleanup.
        (directory / '.result.tmp').replace(directory / 'result.json')
        return 0
    parent = os.environ.get('HRUNGNIR_LIBRARY_PARENT_NETNS')
    if not parent or parent == namespace:
        raise ValueError('Network namespace was not isolated')
    subprocess.run(['ip', 'link', 'set', 'lo', 'up'], check=True)
    names = {name for _, name in socket.if_nameindex()}
    if names != {'lo'}:
        raise ValueError(f'Expected a private loopback-only namespace, found {sorted(names)}')
    directory = pathlib.Path(os.environ['HRUNGNIR_LIBRARY_RUN_DIR']).resolve(strict=True)
    try:
        controls(directory)
        status, output = trace(directory, [sys.executable, str(pathlib.Path(__file__).with_name('library-smoke-supervisor.py'))],
                               env={**os.environ, 'HRUNGNIR_LIBRARY_RUN_DIR': str(directory)})
        check_trace(output)
        if status == 0:
            result = json.loads((directory / 'provisional.json').read_text())
            if result.get('second_profile_native_restore_reader_discussion') is not True:
                raise ValueError('Missing cold-profile Reader evidence')
            result.update(status='passed', external_ip_attempts=0)
            staged = directory / '.result.tmp'
            staged.write_text(json.dumps(result, indent=2) + '\n')
            (directory / 'provisional.json').unlink()
        return status
    finally:
        (directory / 'provisional.json').unlink(missing_ok=True)


if __name__ == '__main__':
    try:
        raise SystemExit(main())
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f'Native library network guard: {error}') from None
