# Uvvy

The desktop prototype combines 1,000 conversations from one Telegram
and two Matrix fixture accounts. No credentials or live protocol libraries are required.
Open a chat, search its history and send a fixture reply. All activity stays
local. No login, network connection or real message delivery is involved.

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

## Read and reply

At 760 logical pixels and above, opening a chat puts it beside the inbox.
Below that width, use **‹ Chats** to return. The inbox starts with keyboard
focus. Type to filter names, accounts, previews and drafts. Select with
the arrow keys and press Enter, or click a chat. Escape clears a filter.

The two **Field notes** rows belong to different accounts. T marks Telegram
Personal, M marks Matrix Work and C marks Matrix Community. Run with
`UVVY_MONO_BADGES=1` to give the badges the same color. The composer always
shows the account that will send the message.

| Control | Effect |
|---|---|
| Ctrl+1, Ctrl+2, Ctrl+3 | Switch between All chats, Unread and Drafts. |
| Tab | Move between the inbox, history and composer when available. |
| Up, Down, Page Up, Page Down, Home, End | Navigate the focused list. |
| Find or Ctrl+F | Search the open chat. Try `#plans` and press Enter for the next match. |
| Done or Escape during search | Restore the previous reading position, draft and focus. |
| Reply, Ctrl+R or Enter in history | Quote the selected message. Cancel clears the quote. |
| Enter in the composer | Send the draft. Shift+Enter inserts a line break. |
| Escape | Return from the composer to history or from history to the inbox. |
| Latest | Jump to the newest message and clear the unread count. |

Use Command in place of Ctrl on macOS. Scroll up and press F3 to test the
new message count. Select **Latest** and press F3 again to follow the end.

### Restart with cached fixture data

Desktop sessions are ephemeral by default. To test restart, launch twice
with the same private file, closing the window normally in between.

```sh
UVVY_FIXTURE_STATE="$PWD/target/fixture-state.json" cargo run --locked
```

This opt-in JSON file stores **plain text**, including fixture messages,
drafts, pending operations, receipts, reading positions and account
connectivity. Use synthetic data only. It is written on normal window
close. Omit the variable to start fresh. The tests and headless tools
run independently of this desktop profile.

## Try the offline accounts

Select a conversation and use these fixture controls.

| Key | Effect |
|---|---|
| F2 | Disconnect or reconnect the selected account. The header shows when it is offline. |
| F3 | Receive a message in the selected conversation while online. |
| F4 | Remove the fixture account until restart and discard its session state. |
| F7 | Fail the next send in the open conversation. Choose Retry to try again. |
| F8 | Simulate a missing acknowledgment. Choose Check to verify the receipt. |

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

Edit [inbox controls](ui/header.syna), [chat cards](ui/chat-card.syna),
[conversation controls](ui/conversation.syna), [message cards](ui/message.syna)
or [composer controls](ui/composer.syna) while the development build is
running. For example, change the message text color, scroll to the start
and check the new rows. All five files are checked before applying a batch. A syntax error leaves the previous
view active and prints a diagnostic. The regular build uses generated
descriptions without development watchers.

Chat rows grow from 72 to 94 pixels for drafts. Message height depends on
wrapped text, a quote and a fixture attachment. Keep geometry changes in
sync with [timeline measurement](src/timeline.rs). The example postcard
comes from Syna’s list-window demo. [View bindings](src/view.rs) consume
[conversation state](src/workflow.rs) independently of mounted rows.
[Session handling](src/session.rs) owns fixture delivery and restart.

## Verify

```sh
cargo test --locked
cargo test --locked --features dev
cargo test --locked --features dev product_test
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo fmt --check
```

The [separate SDK probe](probes/sdk-check/README.md) checks Telegram
and Matrix initialization without accounts. Its own manifest and lockfile
keep native TDLib requirements out of the default desktop build.
