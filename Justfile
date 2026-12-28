# Optional local application settings. Exported variables take precedence.
set dotenv-path := ".env"

# Keep the SDK and build outputs in this checkout, even with old shell exports.
export CARGO_TARGET_DIR := justfile_directory() / "target"
export CARGO_PROFILE_DEV_DEBUG := "0"
version := "1.8.61"
export UVVY_NATIVE := CARGO_TARGET_DIR / ("native/tdlib-" + version)
export LOCAL_TDLIB_PATH := UVVY_NATIVE / "tdlib"
runtime := UVVY_NATIVE / "runtimes/usr/lib/x86_64-linux-gnu"
inherited := env("LD_LIBRARY_PATH", "")
export LD_LIBRARY_PATH := LOCAL_TDLIB_PATH / "lib" + ":" + runtime + if inherited == "" { "" } else { ":" + inherited }

default:
    @just --list

# Start the Linux account picker with both SDKs enabled.
run: _native
    cargo run --locked --features live -- --live

# Build the connected desktop without opening a window.
build: _native
    cargo build --locked --features live

# Run the local suite, including loopback Matrix and pre-login TDLib.
test: _native
    cargo test --locked --all-features

# Check the desktop and tests with both adapters enabled.
clippy: _native
    cargo clippy --locked --all-targets --all-features -- -D warnings

_native:
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ $(uname -sm) != "Linux x86_64" ]]; then
        echo "Uvvy's native SDK setup currently supports Linux x86_64." >&2
        exit 1
    fi
    mkdir -p "$UVVY_NATIVE"
    cd "$UVVY_NATIVE"
    library="tdlib/lib/libtdjson.so.{{ version }}"
    if [[ ! -s "$library" || ! -s tdlib/lib/libtdjson.so ]]; then
        echo "Preparing TDLib {{ version }}"
        url="https://github.com/FedericoBruzzone/tdlib-rs/releases/download/v1.4.0/tdlib-{{ version }}-linux-x86_64.zip"
        digest=997069633f54306ada33776d2c4a530017d2e7325a22e0f12701d52438c37383
        curl --fail --location --retry 2 --output tdlib.zip "$url"
        echo "$digest  tdlib.zip" | sha256sum --check
        unzip -oq tdlib.zip 'tdlib/lib/libtdjson.so*' 'tdlib/include/*'
    fi
    # Ignore ambient library paths when deciding what this checkout needs.
    check_libs() {
        LD_LIBRARY_PATH="$PWD/runtimes/usr/lib/x86_64-linux-gnu" ldd "$library"
    }
    deps=$(check_libs)
    if [[ "$deps" == *"not found"* ]] && command -v apt-get >/dev/null; then
        echo "Extracting Ubuntu C++ runtimes locally"
        packages=$(mktemp -d "$PWD/packages.XXXXXXXX")
        (cd "$packages" && apt-get download libc++1 libc++abi1 llvm-libunwind1)
        for package in "$packages"/*.deb; do
            dpkg-deb --extract "$package" runtimes
        done
        deps=$(check_libs)
    fi
    if [[ "$deps" == *"not found"* ]]; then
        echo "Missing native libraries for TDLib" >&2
        echo "$deps" >&2
        exit 1
    fi
