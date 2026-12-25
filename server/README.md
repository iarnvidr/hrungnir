# Hrungnir Tailnet test reader

This is a standalone Linux deployment. It does not use a Mac, the desktop
profile, or the desktop library preview. Its cache starts empty. Open a
community by typing `r games`, or enter search terms. Refresh, Load more
posts, Download more, Fetch article and Fetch media enqueue server work.
The feed remembers the last successful refresh. Each new listing request
fetches up to five pages from the beginning.

The reader has no network interface. It serves the app and cached responses
over a private Unix socket, proxied by Tailscale Serve. Only the configured
Tailnet user can reach it. It queues typed requests in a shared directory.
The worker uses a single CLI process at a time, the native Rust capture proxy,
WebKitGTK on Xvfb, and the normal Hrungnir cache. Only the worker fetches
Reddit, article and media content. There is no arbitrary URL endpoint.

## Test deployment

Use a dedicated directory on a Linux host with Docker Compose, Tailscale,
Dagger and UID/GID 1000. Build from the repository root in an isolated source
copy. Never send a populated state directory or environment file to the build.
Use the shared engine's admission wrapper where applicable.

```sh
dagger core directory with-directory --path=/ --source=. docker-build --dockerfile=server/Worker.Dockerfile export --path=../worker.tar
docker load -i ../worker.tar
cd server
umask 077
mkdir -p state/data state/cache state/queue state/socket
cp ../reader/fonts/*.ttf static/
cp ../reader/hrungnir.png static/icon-512.png
cp ../src-tauri/icons/128x128@2x.png static/icon.png
```

Set `HRUNGNIR_IMAGE` to the loaded image ID, `PUBLIC_HOST` to the exact
Tailnet DNS name with port 8443, and `TAILNET_LOGIN` to the allowed user's
full Tailscale login in a private `.env` file. Check that the port is free.

```sh
docker compose up -d
tailscale serve --bg --https=8443 unix:$PWD/state/socket/reader.sock
```

Keep Serve as the only ingress. It supplies the user identity and terminates
HTTPS. Do not mount the socket into other services, publish a container port
or enable Funnel. To stop the test, remove only that listener with
`tailscale serve --https=8443 off` then run `docker compose down`.
The state directory persists.

## Browser storage

Use a private device profile. Open the HTTPS address while online once to
install the worker, then add the site to your home screen. Opened discussions
and fetched article text are cached automatically. Press Save offline on each
media file you want to keep locally. The Offline view shows discussions
available on this device. These copies remain readable after disconnecting
from the Tailnet. Clear the site's browser data to remove them. Browser storage
can be evicted under space pressure. Test-server snapshots and exported files
are separate from the desktop FIFO and currently require manual cleanup.
The worker pauses new jobs when the data volume has under 2 GiB free.

## Verification

Run the following through the same shared Dagger engine from a clean source tree.

```sh
dagger core directory with-directory --path=/ --source=. docker-build --dockerfile=server/Check.Dockerfile directory --path=/tmp export --path=../proof
```

This runs the repository's Linux Chromium CDP harness with fixture data,
closes the HTTP server and checks offline app startup, discussion
rendering, local media ranges, the device shelf, identity checks and mobile layout.
Live Reddit fetches require a separate check on the running deployment.
