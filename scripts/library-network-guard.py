#!/usr/bin/env python3
"""Run the Linux native library smoke in a private loopback-only namespace.

Requires permission to create a network namespace, iproute2 and strace. This
checks attempted IP destinations in the traced process tree, not just traffic
that reached a server. It does not monitor host services reached through Unix
sockets; run in a disposable Linux environment without host service mounts.
"""
import ipaddress
import os
import pathlib
import re
import socket
import subprocess
import sys
import tempfile

SYSCALLS = 'connect,sendto,sendmsg,sendmmsg'
CALL = re.compile(r'^\s*(\d+\s+)?(connect|sendto|sendmsg|sendmmsg)\(')
RESUMED = re.compile(r'^\s*(\d+\s+)?<\.\.\. (\w+) resumed>(.*)$')
QUOTED = re.compile(r'"(?:[^"\\]|\\.)*"')
SOCKADDR = re.compile(r'\{sa_family=(AF_\w+)([^{}]*)\}')
IP = re.compile(r'sin_addr=inet_addr\(("[0-9.]+")\)|sin6_addr=inet_pton\(AF_INET6, ("[0-9A-Fa-f:.]+")\)')


def check_trace(text):
    pending = {}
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
            pending[pid and pid.strip(), name] = line.removesuffix('<unfinished ...>')
            continue
        # Keep only address literals when removing quoted syscall payloads.
        structural = QUOTED.sub(lambda match: match[0] if re.fullmatch(r'"[0-9A-Fa-f:.]+"', match[0]) else '""', line)
        addresses = list(SOCKADDR.finditer(structural))
        if structural.count('sa_family=') != len(addresses) or re.search(r'(?:\[|,)\s*\.\.\.(?:,|\])', structural):
            raise ValueError('Incomplete network syscall record')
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
    if pending:
        raise ValueError('Incomplete network trace')


def trace(directory, command):
    log = directory / 'network.trace'
    result = subprocess.run(['strace', '-f', '-qq', '-v', '-s', '128', '-e', f'trace={SYSCALLS}',
                             '-o', str(log), *command], timeout=360)
    text = log.read_text()
    if not text.strip():
        raise ValueError('Network trace is empty')
    return result.returncode, text


def controls(directory):
    code = '''import socket, sys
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
        return subprocess.call(['unshare', '--user', '--map-root-user', '--net', '--',
                                sys.executable, __file__, '--inside-namespace'],
                               env={**os.environ, 'HRUNGNIR_LIBRARY_PARENT_NETNS': namespace})
    parent = os.environ.get('HRUNGNIR_LIBRARY_PARENT_NETNS')
    if not parent or parent == namespace:
        raise ValueError('Network namespace was not isolated')
    subprocess.run(['ip', 'link', 'set', 'lo', 'up'], check=True)
    names = {name for _, name in socket.if_nameindex()}
    if names != {'lo'}:
        raise ValueError(f'Expected a private loopback-only namespace, found {sorted(names)}')
    with tempfile.TemporaryDirectory(prefix='library-network-') as work:
        directory = pathlib.Path(work)
        controls(directory)
        status, output = trace(directory, [sys.executable, str(pathlib.Path(__file__).with_name('library-smoke-supervisor.py'))])
        check_trace(output)
        if status == 0:
            print('PASS: native library smoke; no traced non-loopback IP destination attempts')
        return status


if __name__ == '__main__':
    try:
        raise SystemExit(main())
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f'Native library network guard: {error}') from None
