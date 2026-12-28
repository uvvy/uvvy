# Uvvy SDK probe · Linux x86_64

Temporary standalone check for decisions D7a and D7b. Run from this directory.
The Matrix endpoint is a loopback fixture. The Telegram clients stop before
initialization with application credentials. No actual messaging is tested.

Use Rust 1.99, Python 3, pkg-config, SQLite development headers, OpenSSL 3,
zlib and the Linux runtime dependencies below. Fetch the native library
from the binding maintainer's release. The digest below was checked against
the GitHub release asset metadata.

```sh
curl -fLO https://github.com/FedericoBruzzone/tdlib-rs/releases/download/v1.4.0/tdlib-1.8.61-linux-x86_64.zip
echo '997069633f54306ada33776d2c4a530017d2e7325a22e0f12701d52438c37383  tdlib-1.8.61-linux-x86_64.zip' | sha256sum --check
unzip -q tdlib-1.8.61-linux-x86_64.zip 'tdlib/lib/libtdjson.so*' 'tdlib/include/*'
```

On Ubuntu 26.04, if libc++, libc++abi and LLVM libunwind are missing,
extract the matching packages locally.

```sh
mkdir -p packages
(cd packages && apt-get download libc++1 libc++abi1 llvm-libunwind1)
for pkg in packages/*.deb; do dpkg-deb -x "$pkg" runtimes; done
```

Build and run with local library paths. Verify that every dependency of
libtdjson resolves. Keep this environment local to the probe.

```sh
export LOCAL_TDLIB_PATH="$PWD/tdlib"
export LD_LIBRARY_PATH="$PWD/tdlib/lib:$PWD/runtimes/usr/lib/x86_64-linux-gnu"
ldd tdlib/lib/libtdjson.so
CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked
python3 check.py
```
