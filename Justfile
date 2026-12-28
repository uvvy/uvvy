# Optional local application settings. Exported variables take precedence.
set dotenv-path := ".env"

# Keep the SDK and build outputs in this checkout, even with old shell exports.
export CARGO_TARGET_DIR := justfile_directory() / "target"
export CARGO_PROFILE_DEV_DEBUG := "0"
default:
    @just --list

# Start the Linux desktop with both protocols.
run:
    cargo run --locked --features live -- --live

build:
    cargo build --locked --features live

# Offline Telegram tests and loopback Matrix integration.
test:
    cargo test --locked --all-features

clippy:
    cargo clippy --locked --all-targets --all-features -- -D warnings
