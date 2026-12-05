# Contributing to FFsake

Thank you for your interest in contributing to **FFsake**!

## Development Setup

1. Install the [Rust stable toolchain](https://rustup.rs/).
2. Ensure `ffmpeg` and `ffprobe` are installed and available on `PATH`.
3. Build and run:
   ```bash
   cargo run
   ```
4. Run all tests:
   ```bash
   cargo test
   ```

## Guidelines

- Keep command-generation and validation logic pure inside `src/command_builder.rs` with unit tests in `tests/command_builder_tests.rs`.
- Verify any new FFmpeg flags or filter expressions against real `ffmpeg` in `tests/ffmpeg_integration_tests.rs`.
- Keep custom Slint controls inside `ui/components.slint` using tokens from `ui/theme.slint` so both Dark Graphite and Soft Off-White remain consistent.
