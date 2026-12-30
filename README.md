# Uvvy

Uvvy starts with Telegram and Matrix enabled. Running without arguments
checks saved sessions and opens Accounts if none are available. Connecting
to a service can update read receipts and deliver messages.

## Run

Use a current stable Rust toolchain, `just` and the [Syna workspace](../syna)
in a sibling directory named `syna`, including its vendored macOS
accessibility patch. On Ubuntu install `pkg-config`, `libdbus-1-dev`,
`libfontconfig1-dev` and `libxkbcommon-dev`. Matrix builds bundled SQLite.
On Linux, use an unlocked Secret Service collection.

| Command | Purpose |
|---|---|
| `just run` | Build and start the live release, loading optional application settings from `.env`. |
| `just release` | Build the live release without opening a window. |
| `just build` | Build the live debug binary. |
| `just fake` | Start the offline fixture desktop. |
| `just test` | Exercise both the default and all-feature builds with synthetic accounts and loopback services. |
| `just clippy` | Lint both configurations. |

### Fixture desktop

The `fake` feature compiles the offline tools. The first argument must be
`--fake-data` to select them. Even a build with `--all-features` starts
live without arguments. A regular binary rejects fixture requests before
opening any account. The old `live` feature and `--live` flag are retired.

```sh
cargo run --locked --features fake -- --fake-data
SYNA_DEV=1 cargo run --locked --features dev,fake -- --fake-data
cargo run --locked --features fake -- --fake-data --headless
```

The fixture desktop combines 1,000 conversations across three synthetic
accounts. It skips keyring access, session restore and network connections.
Headless mode writes `inbox.png` in the current directory. On Windows,
set `$env:SYNA_DEV = "1"` in PowerShell before starting the development build.

### Build Windows x64 on Linux

Install `mingw-w64` and, for local execution, Wine. Run `just windows-setup`
once per Rust toolchain to install the GNU Windows target.

| Command | Output |
|---|---|
| `just windows` | Live `target/x86_64-pc-windows-gnu/release/uvvy.exe`. |
| `just windows-fixture` | Separate debug executable with fixture support. |
| `just windows-test` | Render a fresh headless inbox PNG and replay seed 48 under Wine. |
| `just windows-fake` | Open the interactive offline desktop under Wine. |

Wine recipes use a separate prefix in `target/wine-uvvy`. Both pass
`--fake-data`. Running the debug executable by hand without that flag
starts live. Validate credential persistence, graphics and sign-in on
native Windows before distribution.

### GitHub Actions

The [desktop workflow](.github/workflows/desktop.yml) builds on manual
dispatch or a `v*` tag. The artifacts contain a Linux x64 executable,
a macOS Apple Silicon executable and a Windows x64 MSVC executable.
Unix binaries are tarred to retain executable permissions. These are
unsigned builds. The workflow never launches them or embeds Telegram
credentials. Supply the Telegram application pair at runtime.

CI checks out `metta-systems/syna` alongside Uvvy. Set the repository
variable `SYNA_REF` to a compatible Syna commit for reproducible builds.
Otherwise CI uses Syna’s default branch. For a private sibling repository,
set `SYNA_READ_TOKEN` to a token with read access to that repository.

## Accounts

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
reopens automatically. Secret chats are excluded. Sign in once after
switching to the Rust client. Old client sessions cannot be imported.
Removing the old local database leaves its server-side device session
listed until you terminate it under **Settings → Devices** in Telegram.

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
open the system default browser. The latter uses OAuth dynamic
registration and needs `UVVY_CLIENT_URI` set to the HTTPS application
homepage. F10 accepts a recovery key. F11 requests verification from
another trusted device using the three decimal codes.

### Account controls

Each `just run` checks all four slots in the background. Uvvy opens
the combined inbox as accounts reconnect. If none can reconnect, the
account picker opens. Use F9 to check a specific slot for errors.
Keep the same OS user, unlocked credential store and data directory across
runs. Telegram also needs its application ID and hash on each run.

Closing the window or disconnecting keeps the login for next time.
Signing out or receiving a session revocation from the service removes
that slot’s saved login. A connection error leaves it intact.

- Press F9 or click the top-left menu to manage two slots per protocol. Use the
  arrows to select a slot. Type or paste with Ctrl+V. Enter continues
  and Escape cancels a prompt. F6 disconnects the selected account
  while keeping the saved session. Sign out requires confirmation.
- Choose Join on an invitation. Ctrl+E edits your selected text. Ctrl+D
  asks before deleting your selected message. Latest sends a read receipt.
  An ambiguous send stays under review. Check refreshes the timeline
  without sending a second copy.

Each slot has a private directory under the platform’s local application
data directory. Linux uses `$XDG_DATA_HOME/uvvy/sessions` (normally
`~/.local/share/uvvy/sessions`), macOS uses
`~/Library/Application Support/uvvy/sessions` and Windows uses
`%LOCALAPPDATA%\uvvy\sessions`. Linux Secret Service and macOS Keychain
store per-slot keys and Matrix session data. Windows Credential Manager
holds the slot key and folder identifier. Variable-length Matrix login
data lives in an authenticated, encrypted file under that folder.
Uvvy’s Telegram adapter uses
redb with encrypted records for authorization, peers, update cursors,
the inbox and up to 200 recent loaded messages per chat. Older history
requires a network connection. Signing out clears that slot’s key and
Telegram database. Matrix continues to use its SDK store. Connected mode skips fixture profiles and development reloads.
Drafts and reading positions are currently in memory for the active session.
Never put account secrets in arguments, environment variables or source files.

## Search and organization

Click the magnifying glass in the inbox or press **Ctrl+K**. The first list combines loaded chats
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

From 760 logical pixels, the inbox stays beside the conversation. A
centered prompt appears on the wallpaper until you open a chat. Below
760 pixels, use the back arrow to return. The inbox starts with keyboard
focus. Type to filter names, accounts, previews and drafts. Select with
the arrow keys and press Enter, or click a chat. Escape clears a filter.

The [folder rail](ui/folders.syna) has All chats, Unread and Drafts,
shortcuts to loaded account folders, the full folder browser and saved
filters. Shortcuts show their account and unread chat count. Choose
All chats to leave a folder. Small windows keep the full browser available
when the shortcuts no longer fit.

Visible live chats request small Telegram profile pictures or Matrix room
avatars, up to three at once. Leaving the inbox cancels pending requests.
The decoded cache is in memory and scoped to the signed-in session. An
unavailable photo falls back to initials. Account badges remain visible.

The two **Field notes** rows belong to different accounts. T marks Telegram
Personal, M marks Matrix Work and C marks Matrix Community. Run with
`UVVY_MONO_BADGES=1` to give the badges the same color. The badge beside the
emoji button identifies the sending account. Click the smiley to choose
an emoji and insert it in the draft.

| Control | Effect |
|---|---|
| Ctrl+1, Ctrl+2, Ctrl+3 | Switch between All chats, Unread and Drafts. |
| Tab | Move between the inbox, history and composer when available. |
| Up, Down, Page Up, Page Down, Home, End | Navigate the focused list. |
| Conversation magnifying glass or Ctrl+F | Search the open chat. Try `#plans` and press Enter for the next match. |
| Close icon or Escape during search | Restore the previous reading position, draft and focus. |
| Reply arrow, Ctrl+R or Enter in history | Quote the selected message. Cancel clears the quote. |
| Enter in the composer | Send the draft. Shift+Enter inserts a line break. |
| Escape | Return from the composer to history or from history to the inbox. |
| Latest | Jump to the newest message and clear the unread count. |

Use Command in place of Ctrl on macOS. Scroll up and press F3 to test the
new message count. Select **Latest** and press F3 again to follow the end.

### Reading rich messages

Desktop startup extends the bundled DejaVu faces once using Syna’s host
font discovery. On Ubuntu, install `fonts-noto-color-emoji` and restart
Uvvy if Unicode emoji are missing. Telegram custom emoji and animated
stickers need separate media support. The fixture and headless tests use
explicit fonts so their results are independent of the installed fonts.

In **Field notes**, scroll up to the two-image route album and the departure
poll. The fixture uses Markdown for the route update. Incoming plain text
remains literal. Telegram entities and Matrix formatted messages supply
styles, links and spoilers directly. Select a message in history first.

| Control | Action |
| --- | --- |
| Drag across text, Ctrl+C | Copy the selection. With no selection, copy the displayed card text. |
| Click an underlined link | Copy its destination. Uvvy does not open it automatically. |
| Click Reveal or Ctrl+Shift+S | Show or hide spoilers on this message. |
| Click an answer or Alt+1 through Alt+9 | Vote on an open poll. The account’s service confirms the result. |
| Right-click a message, press the Menu key or Shift+F10 in history | Open grouped commands. Use the arrows and Enter to choose, Esc to dismiss. |
| Click a quoted message | Jump to its original in loaded history. |
| Click a reaction or choose one in the menu | Add or remove that emoji. Ctrl+Shift+R toggles 👍. |
| Click a photo or Ctrl+O | Open the selected image in the viewer. Use left and right arrows to browse, Esc to cancel or close. |
| Ctrl+Shift+F | Pick a writable conversation on the same account. Repeat the shortcut there to confirm or press Esc to cancel. |

The [message menu](ui/message-menu.syna) follows the clicked message or
individual album photo. Actions depend on the message, account and room.
You can reply, select or copy text, copy an available message link, change
personal labels, open media and toggle spoilers. In connected mode you can
edit your own plain text or request deletion with confirmation.

**Forward** opens recent and favorite recipients and a searchable **Choose
chat…** option. Shortcuts include writable chats from this account. Uvvy
recognizes Matrix favorites, a Favorites folder and the personal chat label
`favorite`. Recent visits last for the current run. Check the destination
and click **Forward here** or press Ctrl+Shift+F to confirm. Esc cancels.
Telegram forwards the original through the service. Matrix sends a text
copy with the sender’s name.

Photos appear as their cards enter the viewport. Telegram groups adjacent
photos from the same album into a grid. Each tile has its own caption,
search target and reply destination. Matrix images use the sender’s
thumbnail when available. Plain images can use the homeserver thumbnail
endpoint. Without a thumbnail, encrypted images are retrieved and
decrypted by the Matrix SDK. Telegram link previews use media provided
by Telegram and do not visit the linked site.

Up to three inline previews load at once. Scrolling away cancels pending
work. Decoded thumbnails stay in memory for the active conversation.
Uvvy accepts JPEG, PNG and WebP previews up to 16 MiB encoded and five
megapixels decoded. Protected Telegram photos stay hidden. Stickers,
videos and files can show still previews when available. Playback and
animated stickers are separate work.

### Restart with cached fixture data

Desktop sessions are ephemeral by default. To test restart, launch twice
with the same private file, closing the window normally in between.

```sh
UVVY_FIXTURE_STATE="$PWD/target/fixture-state.json" just fake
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
cargo run --locked --features fake -- --fake-data --headless --replay mixed-inbox --seed 48
cargo run --locked --release --features fake -- --fake-data --bench-cache --messages 10000 --seed 48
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

Rebuild after editing the [message menu](ui/message-menu.syna), [search panel](ui/search.syna),
[result card](ui/search-hit.syna), [gallery](ui/gallery.syna),
[account panel](ui/accounts.syna), [folder rail](ui/folders.syna) or
[empty pane](ui/empty.syna).

The descriptors use flex rows and columns, grids and wrapping media tiles.
The folder rail is 72 pixels wide. In split view the chat list takes
33% of the window, clamped to 270–420 pixels. Its search header is
54 pixels high. Chat rows start at 62 pixels. Folder tags add 10 pixels
and drafts add 22. [Syna paint layers](src/art.rs) draw the original
wallpaper and toolbar icons.

Text bubbles fit their content up to 430 pixels. Message height depends on
wrapped text, the quote preview, wrapping reaction chips and the [reserved media grid](src/inline.rs). Keep
bubble insets in sync with [timeline measurement](src/timeline.rs) and
[selection geometry](src/card_actions.rs). Preserve the composer’s
`entryLine/editor/well/input` slot when changing its layout. The native
editor follows that slot and keeps its selection across reloads. The
search field and gallery image follow their own slots.

To render synthetic conversations with the desktop font stack, use an
existing output directory and run the fixture tests from this checkout.

```sh
UVVY_CAPTURE_DIR=/tmp UVVY_CAPTURE_DESKTOP_FONTS=1 cargo test --locked product_test
```

The example postcard
comes from Syna’s list-window demo. [View bindings](src/view.rs) consume
[conversation state](src/workflow.rs) independently of mounted rows.
[Session handling](src/session.rs) owns fixture delivery and restart.

## Verify

```sh
cargo test --locked
# Requires Ubuntu Noto Color Emoji
cargo test --locked desktop_inbox_and_message -- --ignored --nocapture
cargo test --locked --features dev
cargo test --locked --features dev product_test
cargo clippy --locked --all-targets --features dev -- -D warnings
cargo fmt --check
```

The [separate SDK probe](probes/sdk-check/README.md) checks independent Telegram
sender shutdown and Matrix login discovery without accounts.
