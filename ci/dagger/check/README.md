# Hrungnir Linux checks

This Dagger 0.21.11 module exposes `core-rust-tests`, `tauri-tests`, `hygiene`, `build-lint-test`, and `reader-ux` entrypoints. The aggregate `build-lint-test` calls the three checks below, keeping the existing required CI job intact.

- `core-rust-tests`: core Rust clippy and `cargo test --locked`.
- `tauri-tests`: Tauri crate clippy plus the Linux `local_api` socket tests.
- `hygiene`: `cargo fmt --check` and packaging-policy tests.

Run checks locally with `dagger call -m ci/dagger/check core-rust-tests --source .`, `dagger call -m ci/dagger/check tauri-tests --source .`, `dagger call -m ci/dagger/check hygiene --source .`, or the aggregate `dagger call -m ci/dagger/check build-lint-test --source .`. The reader entrypoint is `dagger call -m ci/dagger/check reader-ux --source .`.
