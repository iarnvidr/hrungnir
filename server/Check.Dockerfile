FROM python:3.12-slim-bookworm@sha256:e697c81897302a4c4333bade000d98038fbb21eb064f8ee1fd42d02ebcd9d337
RUN apt-get update && apt-get install -y --no-install-recommends chromium && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY tests/reader-ux tests/reader-ux
RUN python3 -m pip install --disable-pip-version-check --no-cache-dir -r tests/reader-ux/requirements.txt
COPY server server
COPY reader/fonts/*.ttf server/static/
COPY reader/hrungnir.png server/static/icon-512.png
COPY src-tauri/icons/128x128@2x.png server/static/icon.png
ENV READER_UX_CONTAINER=1
RUN python3 server/check.py
