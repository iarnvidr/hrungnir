FROM rust:1.99.1-bookworm@sha256:9181b56c2a21ab1d5e73cffe04fc762426d30aa7fac3c91141dd033f49a7fc8b AS compile
RUN apt-get update && apt-get install -y --no-install-recommends build-essential pkg-config libssl-dev libxdo-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY src-tauri src-tauri
COPY reader reader
COPY fixtures fixtures
COPY licenses licenses
ENV CARGO_PROFILE_RELEASE_OPT_LEVEL=1 CARGO_PROFILE_RELEASE_CODEGEN_UNITS=32
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/src-tauri/target cargo build --jobs 4 --release --locked --features custom-protocol --manifest-path src-tauri/Cargo.toml --bin offline-reader-desktop && install -s src-tauri/target/release/offline-reader-desktop /usr/local/bin/hrungnir

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates dbus-x11 xvfb xauth fonts-dejavu-core libwebkit2gtk-4.1-0 libxdo3 libayatana-appindicator3-1 gstreamer1.0-plugins-good ffmpeg yt-dlp python3 \
    && rm -rf /var/lib/apt/lists/* && mkdir -p /opt/hrungnir/bin && ln -s /usr/bin/ffmpeg /usr/bin/yt-dlp /opt/hrungnir/bin/
COPY --from=compile /usr/local/bin/hrungnir /opt/hrungnir/hrungnir
RUN groupadd -g 1000 reader && useradd -u 1000 -g reader -d /data -s /usr/sbin/nologin reader
USER 1000:1000
ENV HOME=/data GDK_BACKEND=x11 WEBKIT_DISABLE_DMABUF_RENDERER=1 LIBGL_ALWAYS_SOFTWARE=1
WORKDIR /opt/hrungnir
ENTRYPOINT ["dbus-run-session","--","xvfb-run","-a","-s","-screen 0 1280x900x24 -nolisten tcp","python3","-B","/app/worker.py"]
