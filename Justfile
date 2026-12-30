# Optional local application settings. Exported variables take precedence.
set dotenv-path := ".env"

export CARGO_TARGET_DIR := justfile_directory() / "target"
export CARGO_PROFILE_DEV_DEBUG := "0"
windows_target := "x86_64-pc-windows-gnu"

default:
    @just --list

# Start the live desktop with both protocols.
run:
    cargo run --release --locked

# Start an offline desktop with fixture accounts.
fake:
    cargo run --locked --features fake -- --fake-data

build:
    cargo build --locked

release:
    cargo build --locked --release

# Mocked accounts and loopback Matrix integration.
test:
    cargo test --locked
    cargo test --locked --all-features

clippy:
    cargo clippy --locked --all-targets -- -D warnings
    cargo clippy --locked --all-targets --all-features -- -D warnings

# Linux host setup. Install MinGW-w64 and Wine separately.
windows-setup:
    rustup target add {{windows_target}}

_windows-tools:
    @rustup target list --installed | grep -Fxq {{windows_target}} || { echo "Run just windows-setup first" >&2; exit 1; }
    @for tool in gcc g++ ar dlltool windres; do command -v "x86_64-w64-mingw32-$tool" >/dev/null || { echo "Missing x86_64-w64-mingw32-$tool. Install mingw-w64." >&2; exit 1; }; done

# Cross-build the live Windows x64 release without launching it.
windows: _windows-tools
    UVVY_EMBED_TELEGRAM=1 cargo build --locked --release --target {{windows_target}}

# Build a separate debug executable so smoke runs never overwrite the live release.
windows-fixture: _windows-tools
    UVVY_EMBED_TELEGRAM=0 cargo build --locked --target {{windows_target}} --features fake

_wine:
    @command -v wine >/dev/null || { echo "Install Wine to run Windows builds locally" >&2; exit 1; }

# Render a synthetic inbox and replay the deterministic fixture under Wine.
windows-test: _wine windows-fixture
    #!/usr/bin/env bash
    set -euo pipefail
    export WINEPREFIX="$CARGO_TARGET_DIR/wine-uvvy"
    cd "$CARGO_TARGET_DIR/{{windows_target}}/debug"
    out="$(mktemp -d smoke.XXXXXXXX)"
    cd "$out"
    wine ../uvvy.exe --fake-data --headless
    test -s inbox.png
    wine ../uvvy.exe --fake-data --replay mixed-inbox --seed 48
    echo "Rendered $PWD/inbox.png"

# Open the interactive Windows fixture desktop under Wine.
windows-fake: _wine windows-fixture
    WINEPREFIX="$CARGO_TARGET_DIR/wine-uvvy" wine "$CARGO_TARGET_DIR/{{windows_target}}/debug/uvvy.exe" --fake-data
