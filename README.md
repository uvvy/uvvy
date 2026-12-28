# Uvvy

The desktop prototype combines 1,000 conversations from one Telegram
and two Matrix fixture accounts. No credentials or live protocol libraries are required.
The prototype exercises inbox selection and filtering. Opening a conversation
and sending messages are later milestones.

## Run

Use Rust 2024 with a recent stable toolchain. This checkout expects its
[sibling Syna checkout](../syna) at `../syna`, including the workspace's
vendored macOS accessibility patch. Run from this directory.

```sh
cargo run --locked
SYNA_DEV=1 cargo run --locked --features dev
cargo run --locked -- --headless
```

The desktop uses Syna's winit and wgpu host. The last command writes
`inbox.png` with the CPU renderer without opening a window. On Windows,
set `$env:SYNA_DEV = "1"` before running the development build in PowerShell.

Click a chat or use Up, Down, Page Up, Page Down, Home and End. The
header identifies the selected account. T is Telegram Personal, M is
Matrix Work and C is Matrix Community. The two Field notes rows belong
to different accounts. Type to filter names, accounts or message previews.
Backspace edits the filter. Escape restores the original position and selection.

## Try the offline accounts

Select a conversation and use these fixture controls.

| Key | Effect |
|---|---|
| F2 | Disconnect or reconnect the selected account. The header shows when it is offline. |
| F3 | Receive a message in the selected conversation while online. |
| F4 | Remove the selected fixture account until restart. |

Try F3 in the first Field notes row. The second row with the same title
belongs to another account, so its preview and unread count stay unchanged.
Removing Telegram leaves 600 Matrix conversations.

[The domain model](src/domain.rs) scopes conversations to an adapter,
account and session generation. Messages belong to a conversation.
[The fixtures](src/fixtures.rs) supply login steps and normalized events.
The window receives updates through Syna's mailbox. Only the window
owner updates the cards and search results.

## Replay and measure

```sh
cargo run --locked -- --headless --replay mixed-inbox --seed 48
cargo run --locked --release -- --bench-cache --messages 10000 --seed 48
```

Replay compares incremental account state with a fresh reduction after
every event. The seed determines delivery order. The trace delays one
login, duplicates updates, fills the mailbox and exercises stale history,
permission changes, replies, disconnects and session replacement.
A mismatch exits with an error and reports the first divergent step and
the preceding delivery order without message bodies.

The benchmark builds a synthetic multilingual history in RAM and checks
50-message pages and a linear hashtag scan. It reports build time and
p50, p95 and p99 over 100 runs after one warm-up. SDK, disk and rendering
costs are outside this measurement.

## Edit the appearance

Edit [the chat card](ui/chat-card.syna) or [the header](ui/header.syna)
while the development build is running. For example, change the name
color in the card, scroll to the end and check the new rows. Both files
are checked before applying a batch. A syntax error leaves the previous
view active and prints a diagnostic. The regular build uses generated
descriptions without development watchers.

The list uses fixed 72 px chat rows and an 88 px header. Keep artwork
within those bounds. Presentation data lives in [model.rs](src/model.rs).
[view.rs](src/view.rs) defines native text and badge components and the
descriptor bindings. The list owns keys, selection and scrolling.

## Verify

```sh
cargo test --locked
cargo test --locked --features dev
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo fmt --check
```

The [separate SDK probe](probes/sdk-check/README.md) checks Telegram
and Matrix initialization without accounts. Its own manifest and lockfile
keep native TDLib requirements out of the default desktop build.
