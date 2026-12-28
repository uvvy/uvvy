# Offline SDK probe

Run from this directory. The probe starts two Grammers sender pools without
making a Telegram request. It checks independent shutdown and queries a
synthetic Matrix endpoint on loopback. No account or app credentials are used.

```sh
cargo build --locked
python3 check.py
```
