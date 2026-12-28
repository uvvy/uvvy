# Uvvy

By default the desktop prototype combines 1,000 conversations from one Telegram
and two Matrix fixture accounts. No credentials or live protocol libraries are required.
Open a chat, search its history and send a fixture reply. Fixture activity stays
local. No login, network connection or real message delivery is involved.

## Run

For the connected Linux desktop, run the following command from this checkout.

```sh
just run
```

The first run downloads and builds dependencies. See
[connected mode](#connected-mode-on-linux--experimental) for prerequisites
and account setup. To use the fixture desktop instead, follow the steps below.

### Fixture desktop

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

## Connected mode on Linux · experimental

The [account panel](ui/accounts.syna) and both [protocol adapters](src/live)
are opt-in. The normal desktop, replay, headless and benchmark modes stay
on fixtures even when the adapters are compiled in.

The [Justfile](Justfile) targets Linux x86_64. Start with a recent Rust
toolchain, the sibling Syna checkout, `just`, Bash, curl, unzip, pkg-config
and D-Bus development headers. Account storage uses an unlocked desktop
Secret Service collection.

On first use the recipes download TDLib 1.8.61, verify the pinned SHA-256
digest and extract it under `target/native/`. On Ubuntu 26.04, missing
LLVM C++ runtimes are downloaded with APT and unpacked there too. No
system packages are installed. The recipes set the build and library
paths for you and use the checkout's `target/` directory. Clearing
`target/` triggers a fresh setup on the next run.

| Command | Purpose |
|---|---|
| `just run` | Build, restore saved accounts and open the inbox. |
| `just build` | Build the same binary without opening a window. |
| `just test` | Run all local tests, including the loopback server. |
| `just clippy` | Check all targets with both adapters enabled. |

Tests use an in-memory Matrix client on loopback, TDLib before account
initialization and synthetic UI events. They avoid the desktop keyring.
Live reads and writes await separate testing with dedicated accounts.
Adding or restoring an account contacts its service. Sends, edits,
deletions, read receipts and joining a room affect that account.

### Telegram

Telegram requires a registered application's ID and hash before either
QR or phone sign-in. These values identify the client. They are shared
across Telegram slots and separate from your personal login.

For a development checkout, open [API development tools](https://my.telegram.org)
and follow [Telegram’s application registration instructions](https://core.telegram.org/api/obtaining_api_id).
Export `TELEGRAM_API_ID` and `TELEGRAM_API_HASH` in your shell or copy
[.env.example](.env.example) to `.env` next to the Justfile, uncomment the
two lines and replace the placeholders. Keep that file private. The
Justfile loads it automatically and shell exports take precedence.

Run `just run` and choose **QR code**. On a signed-in phone open
**Telegram → Settings → Devices → Link Desktop Device** and scan the
rotating code. **Phone number** is also available. A saved session
reopens automatically. Secret chats are excluded.

For a build that includes the pair, set both values and run
`UVVY_EMBED_TELEGRAM=1 just build`. Anyone with the binary or build
artifacts can recover embedded values. The default build reads only
the runtime environment. When overriding an embedded pair, supply both
values together. Never include personal passwords or session tokens.

### Matrix

Select a Matrix slot with the arrows and choose **Add / restore**.
Enter your Matrix ID, for example `@alice:matrix.org`, or the server
name or HTTPS homeserver URL. Choose a sign-in method supported by that
server. **Password** stays in Uvvy. **Single sign-on** and **Browser**
open the default browser via `xdg-open`. The latter uses OAuth dynamic
registration and needs `UVVY_CLIENT_URI` set to the HTTPS application
homepage. F10 accepts a recovery key. F11 requests verification from
another trusted device using the three decimal codes.

### Account controls

Each `just run` checks all four slots in the background. Uvvy opens
the combined inbox as accounts reconnect. If none can reconnect, the
account picker opens. Use F9 to check a specific slot for errors.
Keep the same Linux user, unlocked keyring and data directory across
runs. Telegram also needs its application ID and hash on each run.

Closing the window or disconnecting keeps the login for next time.
Signing out or receiving a session revocation from the service removes
that slot’s saved login. A connection error leaves it intact.

- Press F9 or click Accounts to manage two slots per protocol. Use the
  arrows to select a slot. Type or paste with Ctrl+V. Enter continues
  and Escape cancels a prompt. F6 disconnects the selected account
  while keeping the saved session. Sign out requires confirmation.
- Choose Join on an invitation. Ctrl+E edits your selected text. Ctrl+D
  asks before deleting your selected message. Latest sends a read receipt.
  An ambiguous send stays under review. Check refreshes the timeline
  without sending a second copy.

Secret Service stores the SDK database passphrases and Matrix session
data. The SDKs use separate private directories under
`$XDG_DATA_HOME/uvvy/sessions` (default `~/.local/share/uvvy/sessions`).
Sign-out removes the keyring entry. The old SDK directories can remain on
disk. Connected mode skips fixture profiles and development reloads.
Drafts and reading positions are currently in memory for the active session.
Never put account secrets in arguments, environment variables or source files.

## Search and organization

Click **Search** or press **Ctrl+K**. The first list combines loaded chats
and matching messages from every account. Use **All results ▾** or Tab
to choose a collection. Open a chat first for **This chat**, **Members**,
**Admins** or **Banned**. Blocked people belong to an account.

| Control | Effect |
|---|---|
| ↑, ↓, Page Up, Page Down | Navigate the full list, including results beyond the fifth. |
| Enter or click a row | Open a conversation, jump to a message, select a scope or apply a choice. |
| Escape | Back out of a menu or return to the previous selection and draft. |
| Clear or Ctrl+L | Clear the field. |
| Filters or Ctrl+P | Insert a filter. Type its value if needed. |
| Sources or Ctrl+G | Choose an account for a lookup, a retry or the next page. |
| Save or Ctrl+S | Name the current local filter. Reuse a name to replace it. |
| Label or Ctrl+B | Edit the selected chat or message’s personal labels. Separate labels with spaces. |
| ★ | Toggle a favorite in the media collections. |

Try `from:Iris #plans` in a fixture conversation. Hashtags match whole
tokens, so `#plan` misses `#plans`. Matching uses Unicode normalization and
case folding. Combine free text with filters, quoting values that contain
spaces. Dates use UTC.

| Search for | Examples |
|---|---|
| Chats | `account:matrix/1 is:unread`, `is:pinned`, `is:muted`, `is:archived`, `is:draft`, `folder:"Field notes"` |
| Messages | `date:2026-12-28`, `before:2027-01-01`, `after:2026-06-30`, `thread:98`, `type:photo`, `tag:weekend` |
| People | `@handle`, `role:admin`, `role:banned`, `role:blocked` |
| Media | `pack:weekend`, `is:recent`, `is:favorite`, `coffee` |

Typing searches loaded data only. **Sources** explains the destination
before a request. Selecting a source runs one lookup. Repeat for another
account or another available page. Matrix offers people lookup in its user
directory. All Matrix message matching stays local, including encrypted
rooms. **Older** in **This chat** requests earlier history. Use Ctrl+F
inside a chat to step between matches with Enter and Shift+Enter.

Telegram offers chat, contact and message lookup. Member, admin, banned
and blocked lists are filtered locally after fetching. Permissions and
service limits can leave results incomplete. Sticker and GIF hits are
metadata previews. Selecting an emoji inserts it into a writable draft.

Under **Folders**, choose **Sources** and select a Telegram account to
load its ordered folders. Highlight a folder and choose **Manage** to
rename it, move it up or change whether it includes the open chat.
Create a folder with the open chat as its first member. These actions
change the Telegram account. Matrix Spaces and room tags are read-only.

**Saved filters** reopens a named query locally. Use **Remove** to forget
it. Labels and saved filters stay on this device. The live desktop stores
them and media preferences in `$XDG_DATA_HOME/uvvy/organization.json`
(default `~/.local/share/uvvy/organization.json`). The file is private
to the Unix user and unencrypted. It contains explicitly saved query
text, labels and opaque identifiers. Sign-out leaves the file in place.
Fixture preferences persist beside `UVVY_FIXTURE_STATE` when configured.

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

The [search panel](ui/search.syna) and [result card](ui/search-hit.syna)
are compiled when you build Uvvy. Restart after changing them.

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
cargo clippy --locked --all-targets --features dev -- -D warnings
cargo fmt --check
```

The [separate SDK probe](probes/sdk-check/README.md) checks Telegram
and Matrix initialization without accounts. Its own manifest and lockfile
keep native TDLib requirements out of the default desktop build.
