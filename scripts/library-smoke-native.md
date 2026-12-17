# Guarded native library smoke (Linux)

Use a disposable Linux worker with permission for unprivileged user and network
namespaces and ptrace; do not mount host session or system bus sockets. Install
WebKitGTK/WebKitWebDriver, `tauri-driver`, `Xvfb`, `xvfb-run`, `xauth`, `xdotool`,
`dbus-run-session`, `strace`, `unshare`, `ip`, and Python 3.10+ with
PyGObject and the Gdk 3 typelib.

Use `strace` with the verbose `sendmmsg` decoder found in upstream v6.1 or
later. In v6.1, [`src/mmsghdr.c`](https://github.com/strace/strace/blob/4402d774ae61bea263f022dd5846062b8c2976be/src/mmsghdr.c)
explicitly decodes the input vector even when `sendmmsg` fails. The preflight
checks the installed tracer rather than trusting its version string: each
probe must yield the exact syscall and destination in one complete record,
and each documentation-address probe must also record failure. An opaque
vector is inconclusive and stops the run; it does not count as a blocked send
or as evidence of no external attempt.

Build the unsigned development binary using the pinned Rust Tauri CLI:

```sh
cargo tauri build --debug --no-bundle --config src-tauri/tauri.dev.conf.json
mkdir -p var
ffmpeg -f lavfi -i color=c=black:s=320x240:r=24 -t 3 -c:v libx264 -profile:v baseline -pix_fmt yuv420p var/compact-fixture.mp4
python3 scripts/library-network-guard.py
```

The expected executable is `src-tauri/target/debug/offline-reader-desktop`.
Do not substitute an installed app. The guarded invocation owns its own display,
WebDrivers, and isolated XDG roots; `library-smoke.py` directly is the legacy,
unguarded entry point. The guarded `var/library-smoke/guarded-*/result.json`
exists only after successful native smoke teardown and trace validation. If cancellation forces launcher termination and namespace exit cannot be
confirmed, the run does not publish a result. It leaves the private `profiles/`
scratch in that run directory; remove it only after confirming the namespace
has stopped, or discard the disposable worker. The
trace checks non-loopback IP destinations, not requests brokered by host Unix
socket services. Leave `HRUNGNIR_LINKED_BUNDLE` unset for the synthetic discussion
journey; a linked-article ZIP fixture is optional and not covered by default.
