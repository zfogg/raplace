# Development instructions

- Keep the latest `main` build of `raplace` installed locally as you develop so downstream projects (such as `ascii-chat`) pick up the current binary:
  - Unix: `~/.local/bin/raplace` (default `make && make install`, without `sudo`).
  - Windows: `~/bin/raplace.exe` (default `make && make install`, which uses `PREFIX=$(HOME)` so binaries install into `~/bin`).
- Run `make && make test` (or `cargo test --locked`) before pushing changes, and reinstall with `make install` whenever `main` changes.
- Keep the version in `Cargo.toml`, `Cargo.lock`, and `CMakeLists.txt` in sync when bumping versions.
