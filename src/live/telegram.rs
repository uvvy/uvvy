//! TDLib multiplexes every client (including function results) through a
//! single blocking receive call. Never wait for UI capacity on that thread.
mod lookup;
use super::*;
use domain::Body;
use e::{AuthorizationState as Auth, Update};
use std::sync::{Mutex, OnceLock};
use tdlib_rs::{enums as e, functions as td, types as t};

#[derive(Default)]
struct Routes {
    clients: BTreeMap<i32, mpsc::UnboundedSender<Box<Update>>>,
}

impl Routes {
    fn subscribe(&mut self, id: i32) -> mpsc::UnboundedReceiver<Box<Update>> {
        // Initial sync can deliver thousands of updates before the reply
        // that wakes this account. The same reader resolves that reply, so
        // it must neither block nor drop deltas. Only this SDK handoff can
        // grow with a burst. Commands and the UI mailbox remain bounded.
        let (tx, rx) = mpsc::unbounded_channel();
        self.clients.insert(id, tx);
        rx
    }

    fn dispatch(&mut self, id: i32, update: Update) {
        if let Some(tx) = self.clients.get(&id)
            && tx.send(Box::new(update)).is_err()
        {
            self.clients.remove(&id);
        }
    }
}

fn routes() -> &'static Mutex<Routes> {
    static ROUTES: OnceLock<Mutex<Routes>> = OnceLock::new();
    ROUTES.get_or_init(|| {
        std::thread::spawn(|| {
            loop {
                if let Some((update, id)) = tdlib_rs::receive() {
                    routes().lock().unwrap().dispatch(id, update);
                }
            }
        });
        Mutex::default()
    })
}

struct Client(i32);
impl Client {
    fn new() -> (Self, mpsc::UnboundedReceiver<Box<Update>>) {
        let id = tdlib_rs::create_client();
        let rx = routes().lock().unwrap().subscribe(id);
        (Self(id), rx)
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        let id = self.0;
        routes().lock().unwrap().clients.remove(&id);
        tokio::spawn(async move {
            let _ = td::close(id).await;
        });
    }
}

async fn report(sink: &Sink, error: t::Error) -> Result<()> {
    if error.code == 429 {
        let seconds = error
            .message
            .split_whitespace()
            .next_back()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(60);
        sink.emit(Notice::Status(
            "Telegram rate limit. Wait before trying again.",
        ))
        .await?;
        tokio::time::sleep(Duration::from_secs(seconds.into())).await;
        sink.emit(Notice::Status("Ready to try again")).await
    } else {
        sink.emit(Notice::Status(
            "Telegram rejected the request. Check permissions or try again.",
        ))
        .await
    }
}

#[derive(Clone, Copy)]
pub(super) enum Login {
    Restore,
    Qr,
    Phone,
}

pub(super) const SETUP: &str = "Configure Telegram app ID";
const INVALID: &str =
    "Check TELEGRAM_API_ID (positive number) and TELEGRAM_API_HASH (32 hex characters).";

fn parse_credentials(id: Option<&str>, hash: Option<&str>) -> Result<(i32, Secret)> {
    let id = id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(SETUP)?
        .parse::<i32>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or(INVALID)?;
    let hash = hash
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(SETUP)?;
    if hash.len() != 32 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(INVALID);
    }
    Ok((id, Secret::new(hash.to_owned())))
}

// Treat a runtime override as a pair, so an incomplete override cannot mix
// two different Telegram application registrations.
pub(super) fn credentials() -> Result<(i32, Secret)> {
    let id = std::env::var("TELEGRAM_API_ID").ok();
    let hash = std::env::var("TELEGRAM_API_HASH").ok().map(Secret::new);
    #[cfg(embed_telegram)]
    if id.is_none() && hash.is_none() {
        return parse_credentials(
            Some(env!("TELEGRAM_API_ID")),
            Some(env!("TELEGRAM_API_HASH")),
        );
    }
    parse_credentials(id.as_deref(), hash.as_ref().map(|s| s.as_str()))
}

async fn challenge(
    sink: &Sink,
    vault: &vault::Vault,
    id: i32,
    state: Auth,
    method: Login,
    api: &(i32, Secret),
) -> Result<()> {
    if matches!(state, Auth::WaitTdlibParameters) {
        let path = vault
            .path()?
            .to_str()
            .ok_or("Invalid data path")?
            .to_owned();
        td::set_tdlib_parameters(
            false,
            path.clone(),
            path,
            vault.key.clone(),
            true,
            true,
            true,
            false,
            api.0,
            api.1.to_string(),
            "en".into(),
            "Desktop".into(),
            "Linux".into(),
            env!("CARGO_PKG_VERSION").into(),
            id,
        )
        .await
        .map_err(
            |_| "Cannot start Telegram. Check the application credentials and data directory.",
        )?;
        return Ok(());
    }
    // Only an explicit sign-in may initiate a QR request or prompt for credentials.
    if matches!(method, Login::Restore) {
        return Err("Telegram sign-in required. Choose QR code or phone number.");
    }
    loop {
        let result = match &state {
            Auth::WaitPhoneNumber if matches!(method, Login::Qr) => {
                sink.emit(Notice::Status("Requesting a QR code from Telegram…")).await?;
                if let Err(error) = td::request_qr_code_authentication(vec![], id).await {
                    report(sink, error).await?;
                    return Err("Telegram could not start QR sign-in. Try again or choose Phone number.");
                }
                return Ok(());
            }
            Auth::WaitOtherDeviceConfirmation(step) => {
                let layers = qr::layers(&step.link)?;
                return sink.emit(Notice::Prompt(Prompt::Scan(layers))).await;
            }
            Auth::WaitPhoneNumber => {
                td::set_authentication_phone_number(
                    sink.input(
                        "Phone number with country code",
                        false,
                        "Use the number linked to Telegram, including + and your country code. Telegram will send you a login code.",
                    )
                        .await?
                        .to_string(),
                    None,
                    id,
                )
                .await
            }
            Auth::WaitCode(_) => {
                td::check_authentication_code(
                    sink.input(
                        "Telegram sign-in code",
                        true,
                        "Check Telegram on your other device or your SMS messages. Never share this code with anyone.",
                    ).await?.to_string(),
                    id,
                )
                .await
            }
            Auth::WaitPassword(_) => {
                td::check_authentication_password(
                    sink.input(
                        "Telegram two-step verification password",
                        true,
                        "Enter the extra password you set in Telegram under Privacy and Security.",
                    )
                        .await?
                        .to_string(),
                    id,
                )
                .await
            }
            Auth::WaitEmailAddress(_) => {
                td::set_authentication_email_address(
                    sink.ask("Telegram sign-in email", true).await?.to_string(),
                    id,
                )
                .await
            }
            Auth::WaitEmailCode(_) => {
                td::check_authentication_email_code(
                    e::EmailAddressAuthentication::Code(t::EmailAddressAuthenticationCode {
                        code: sink.ask("Telegram email code", true).await?.to_string(),
                    }),
                    id,
                )
                .await
            }
            _ => return Err("This Telegram sign-in step requires another client"),
        };
        match result {
            Ok(()) => return Ok(()),
            Err(error) => report(sink, error).await?,
        }
    }
}

fn topic(m: &t::Message) -> Option<u64> {
    match &m.topic_id {
        Some(e::MessageTopic::Thread(t)) => Some(t.message_thread_id as u64),
        Some(e::MessageTopic::Forum(t)) => Some(t.forum_topic_id as u64),
        _ => None,
    }
}
fn media(content: &e::MessageContent) -> &'static str {
    use e::MessageContent::*;
    match content {
        MessageText(_) => "text",
        MessagePhoto(_) => "photo",
        MessageVideo(_) => "video",
        MessageAnimation(_) => "gif",
        MessageSticker(_) => "sticker",
        MessageAudio(_) => "audio",
        MessageVoiceNote(_) => "voice",
        MessageDocument(_) => "file",
        MessagePoll(_) => "poll",
        _ => "other",
    }
}
fn body(content: &e::MessageContent) -> Body {
    match content {
        e::MessageContent::MessageText(text) => Body::Text(text.text.text.clone()),
        e::MessageContent::MessagePhoto(m) if !m.caption.text.is_empty() => {
            Body::Text(m.caption.text.clone())
        }
        e::MessageContent::MessageVideo(m) if !m.caption.text.is_empty() => {
            Body::Text(m.caption.text.clone())
        }
        e::MessageContent::MessageAnimation(m) if !m.caption.text.is_empty() => {
            Body::Text(m.caption.text.clone())
        }
        e::MessageContent::MessageDocument(m) if !m.caption.text.is_empty() => {
            Body::Text(m.caption.text.clone())
        }
        _ => Body::Unsupported,
    }
}
fn text_input(text: String) -> e::InputMessageContent {
    e::InputMessageContent::InputMessageText(t::InputMessageText {
        text: t::FormattedText {
            text,
            entities: vec![],
        },
        link_preview_options: None,
        clear_draft: false,
    })
}

#[derive(Default)]
struct History {
    messages: BTreeMap<i64, Message>,
    cursor: i64,
    exhausted: bool,
    dirty: bool,
}
impl History {
    // TDLib may return a single cached message even for a request of 50.
    // Only a page without any older IDs exhausts this cursor.
    fn advance(&mut self, ids: impl Iterator<Item = i64>) {
        let next = ids.filter(|&id| self.cursor == 0 || id < self.cursor).min();
        self.exhausted = next.is_none();
        if let Some(next) = next {
            self.cursor = next;
        }
    }
}

#[derive(Default)]
struct State {
    chats: BTreeMap<i64, t::Chat>,
    users: BTreeMap<i64, String>,
    folders: BTreeMap<i32, String>,
    order: Vec<i32>,
    main_position: i32,
    handles: BTreeMap<i64, String>,
    contacts: BTreeSet<i64>,
    group_handles: BTreeMap<i64, String>,
    history: BTreeMap<i64, History>,
    pending: BTreeMap<(i64, i64), u64>,
    dirty: bool,
}

impl State {
    fn insert(&mut self, m: t::Message) {
        let Some(history) = self.history.get_mut(&m.chat_id) else {
            return;
        };
        if m.sending_state.is_some() {
            return;
        }
        let mut item = Message::text(m.id as u64, "");
        item.body = body(&m.content);
        item.timestamp = i64::from(m.date);
        item.thread_root = topic(&m);
        item.media = media(&m.content).into();
        item.own = m.is_outgoing;
        item.sender = if m.is_outgoing {
            "You".into()
        } else {
            match m.sender_id {
                e::MessageSender::User(u) => self
                    .users
                    .get(&u.user_id)
                    .cloned()
                    .unwrap_or_else(|| u.user_id.to_string()),
                e::MessageSender::Chat(c) => self
                    .chats
                    .get(&c.chat_id)
                    .map(|chat| chat.title.clone())
                    .unwrap_or_else(|| c.chat_id.to_string()),
            }
        };
        if let Some(e::MessageReplyTo::Message(reply)) = m.reply_to
            && (reply.chat_id == 0 || reply.chat_id == m.chat_id)
        {
            item.reply_to = Some(reply.message_id as u64);
        }
        history.messages.insert(m.id, item);
        history.dirty = true;
    }

    fn flags(&self, chat: &t::Chat) -> String {
        let mut flags = Vec::new();
        if matches!(&chat.r#type,e::ChatType::Private(p) if self.contacts.contains(&p.user_id)) {
            flags.push("contact");
        }
        if chat.positions.iter().any(|p| p.is_pinned) {
            flags.push("pinned");
        }
        if chat.notification_settings.mute_for > 0 {
            flags.push("muted");
        }
        if chat
            .positions
            .iter()
            .any(|p| matches!(p.list, e::ChatList::Archive))
        {
            flags.push("archived");
        }
        flags.join(" ")
    }
    fn listings(&self) -> Vec<Listing> {
        self.chats
            .values()
            .filter(|chat| {
                !matches!(chat.r#type, e::ChatType::Secret(_))
                    && chat.positions.iter().any(|p| p.order != 0)
            })
            .map(|chat| {
                let folders = chat
                    .positions
                    .iter()
                    .filter(|p| p.order != 0)
                    .filter_map(|p| match &p.list {
                        e::ChatList::Folder(f) => self.folders.get(&f.chat_folder_id).cloned(),
                        e::ChatList::Archive => Some("Archive".into()),
                        _ => None,
                    })
                    .collect();
                let last = chat.last_message.as_ref();
                Listing {
                    local: chat.id as u64,
                    name: chat.title.clone(),
                    preview: last
                        .map(|m| body(&m.content).summary().to_owned())
                        .unwrap_or_default(),
                    access: if chat.permissions.can_send_basic_messages {
                        Access::Member
                    } else {
                        Access::ReadOnly
                    },
                    unread: chat.unread_count.max(0) as u32,
                    rank: chat
                        .positions
                        .iter()
                        .find(|p| matches!(p.list, e::ChatList::Main) && p.is_pinned)
                        .map_or_else(|| last.map_or(0, |m| i64::from(m.date) * 1000), |p| p.order),
                    meta: search::Metadata {
                        native: chat.id.to_string(),
                        handle: self.handle(chat),
                        flags: self.flags(chat),
                        ..Default::default()
                    },
                    folders,
                }
            })
            .collect()
    }
    async fn publish(&mut self, sink: &Sink) -> Result<()> {
        if std::mem::take(&mut self.dirty) {
            sink.emit(Notice::Rooms(self.listings())).await?;
        }
        for (&chat, h) in &mut self.history {
            if std::mem::take(&mut h.dirty) {
                sink.emit(Notice::History {
                    local: chat as u64,
                    messages: h.messages.values().cloned().collect(),
                    more: !h.exhausted,
                })
                .await?;
            }
        }
        Ok(())
    }

    async fn page(
        &mut self,
        client: i32,
        chat: i64,
        older: bool,
    ) -> std::result::Result<(), t::Error> {
        let h = self.history.entry(chat).or_default();
        // On a request error publish the unchanged page to re-enable paging.
        h.dirty = true;
        let mut cursor = if older { h.cursor } else { 0 };
        let advance = older || h.cursor == 0;
        let mut count = 0;
        // A short, non-empty page (often just one cached message) is not EOF.
        loop {
            let e::Messages::Messages(page) =
                td::get_chat_history(chat, cursor, 0, 50, false, client).await?;
            let history = self.history.get_mut(&chat).unwrap();
            if advance {
                history.advance(page.messages.iter().flatten().map(|message| message.id));
            }
            let next = history.cursor;
            for message in page.messages.into_iter().flatten() {
                self.insert(message);
                count += 1;
            }
            if next == cursor || count >= 40 || !advance {
                break;
            }
            cursor = next;
        }
        Ok(())
    }

    async fn update(&mut self, sink: &Sink, update: Update) -> Result<()> {
        match update {
            Update::NewChat(u) => {
                self.chats.insert(u.chat.id, u.chat);
            }
            Update::Supergroup(u) => {
                self.group_handles.insert(
                    u.supergroup.id,
                    lookup::handles(u.supergroup.usernames.as_ref()),
                );
            }
            Update::User(u) => {
                self.handles
                    .insert(u.user.id, lookup::handles(u.user.usernames.as_ref()));
                if u.user.is_contact {
                    self.contacts.insert(u.user.id);
                } else {
                    self.contacts.remove(&u.user.id);
                }
                self.users.insert(
                    u.user.id,
                    format!("{} {}", u.user.first_name, u.user.last_name)
                        .trim()
                        .to_owned(),
                );
                if !self.chats.contains_key(&u.user.id) {
                    return Ok(());
                }
            }
            Update::ChatNotificationSettings(u) => {
                if let Some(chat) = self.chats.get_mut(&u.chat_id) {
                    chat.notification_settings = u.notification_settings;
                }
            }
            Update::ChatFolders(u) => {
                self.order = u.chat_folders.iter().map(|f| f.id).collect();
                self.main_position = u.main_chat_list_position;
                self.folders = u
                    .chat_folders
                    .into_iter()
                    .map(|f| (f.id, f.name.text.text))
                    .collect()
            }
            Update::ChatPosition(u) => {
                if let Some(c) = self.chats.get_mut(&u.chat_id) {
                    c.positions.retain(|p| p.list != u.position.list);
                    if u.position.order != 0 {
                        c.positions.push(u.position);
                    }
                }
            }
            Update::ChatLastMessage(u) => {
                if let Some(c) = self.chats.get_mut(&u.chat_id) {
                    c.last_message = u.last_message;
                    c.positions = u.positions;
                }
            }
            Update::ChatDraftMessage(u) => {
                if let Some(c) = self.chats.get_mut(&u.chat_id) {
                    c.positions = u.positions;
                }
            }
            Update::ChatTitle(u) => {
                if let Some(c) = self.chats.get_mut(&u.chat_id) {
                    c.title = u.title;
                }
            }
            Update::ChatPermissions(u) => {
                if let Some(c) = self.chats.get_mut(&u.chat_id) {
                    c.permissions = u.permissions;
                }
            }
            Update::ChatReadInbox(u) => {
                if let Some(c) = self.chats.get_mut(&u.chat_id) {
                    c.unread_count = u.unread_count;
                }
            }
            Update::NewMessage(u) => self.insert(u.message),
            Update::MessageContent(u) => {
                if let Some(c) = self
                    .chats
                    .get_mut(&u.chat_id)
                    .and_then(|c| c.last_message.as_mut())
                    .filter(|m| m.id == u.message_id)
                {
                    c.content = u.new_content.clone();
                }
                if let Some(h) = self.history.get_mut(&u.chat_id)
                    && let Some(m) = h.messages.get_mut(&u.message_id)
                {
                    m.body = body(&u.new_content);
                    m.media = media(&u.new_content).into();
                    m.revision += 1;
                    h.dirty = true;
                }
            }
            Update::DeleteMessages(u) if !u.from_cache => {
                if let Some(h) = self.history.get_mut(&u.chat_id) {
                    for id in u.message_ids {
                        h.messages.remove(&id);
                    }
                    h.dirty = true;
                }
            }
            Update::MessageSendSucceeded(u) => {
                let m = u.message;
                if let Some(key) = self.pending.remove(&(m.chat_id, u.old_message_id)) {
                    sink.receipt(
                        m.chat_id as u64,
                        key,
                        Some(m.id as u64),
                        Delivery::Confirmed,
                    )
                    .await?;
                }
                self.insert(m);
            }
            Update::MessageSendFailed(u) => {
                if let Some(key) = self.pending.remove(&(u.message.chat_id, u.old_message_id)) {
                    sink.receipt(u.message.chat_id as u64, key, None, Delivery::Review)
                        .await?;
                }
                report(sink, u.error).await?;
            }
            Update::ConnectionState(u) => {
                return sink
                    .emit(Notice::Connection(matches!(
                        u.state,
                        e::ConnectionState::Ready
                    )))
                    .await;
            }
            _ => return Ok(()),
        }
        self.dirty = true;
        Ok(())
    }
    async fn command(&mut self, sink: &Sink, id: i32, request: Request) -> Result<()> {
        let result = match request {
            Request::Lookup(req) => {
                return sink
                    .emit(Notice::Matches(
                        req.generation,
                        self.lookup(sink.session, id, req).await,
                    ))
                    .await;
            }
            Request::Folder(generation, op) => {
                return sink
                    .emit(Notice::Matches(
                        generation,
                        self.folder(sink.session, id, op).await,
                    ))
                    .await;
            }
            Request::Around(room, msg) => {
                match td::get_chat_history(room as i64, msg as i64, -15, 32, false, id).await {
                    Ok(e::Messages::Messages(page)) => {
                        for m in page.messages.into_iter().flatten() {
                            self.insert(m);
                        }
                        Ok(())
                    }
                    Err(e) => Err(e),
                }
            }
            Request::Open(room) => self.page(id, room as i64, false).await,
            Request::Older(room) => self.page(id, room as i64, true).await,
            Request::Read(room) => {
                let Some(&last) = self
                    .history
                    .get(&(room as i64))
                    .and_then(|h| h.messages.keys().next_back())
                else {
                    return Ok(());
                };
                td::view_messages(room as i64, vec![last], None, true, id).await
            }
            Request::Send {
                room,
                key,
                parent,
                text,
            } => {
                let reply = parent.map(|p| {
                    e::InputMessageReplyTo::Message(t::InputMessageReplyToMessage {
                        message_id: p as i64,
                        ..Default::default()
                    })
                });
                match td::send_message(room as i64, None, reply, None, text_input(text), id).await {
                    Ok(e::Message::Message(m)) => {
                        if m.sending_state.is_some() {
                            self.pending.insert((m.chat_id, m.id), key);
                        } else {
                            sink.receipt(room, key, Some(m.id as u64), Delivery::Confirmed)
                                .await?;
                            self.insert(m);
                        }
                        Ok(())
                    }
                    Err(e) => {
                        sink.receipt(room, key, None, Delivery::Failed).await?;
                        Err(e)
                    }
                }
            }
            Request::Edit {
                room,
                id: msg,
                text,
            } => td::edit_message_text(room as i64, msg as i64, text_input(text), id)
                .await
                .map(|_| ()),
            Request::Delete { room, id: msg } => {
                td::delete_messages(room as i64, vec![msg as i64], true, id).await
            }
            _ => return Ok(()),
        };
        if let Err(e) = result {
            report(sink, e).await?;
        }
        Ok(())
    }
}

pub async fn run(
    sink: &Sink,
    vault: vault::Vault,
    method: Login,
    mut rx: mpsc::Receiver<Request>,
) -> Result<()> {
    let api = credentials()?;
    let (client, mut updates) = Client::new();
    let id = client.0;
    td::set_log_verbosity_level(0, id)
        .await
        .map_err(|_| "TDLib unavailable")?;
    let mut state = State::default();
    let mut ready = false;
    let mut logout = false;
    let mut lists = vec![e::ChatList::Archive, e::ChatList::Main];
    let mut tick = tokio::time::interval(Duration::from_millis(80));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            update = updates.recv() => match *update.ok_or("Telegram updates interrupted. Reconnect to refresh.")? {
                Update::AuthorizationState(u) => match u.authorization_state {
                    Auth::Ready => {
                        ready = true;
                        sink.emit(Notice::Ready(None)).await?;
                    }
                    Auth::LoggingOut => {
                        ready = false;
                        vault.clear().await?;
                    }
                    Auth::Closing => ready = false,
                    Auth::Closed => {
                        return if logout { Ok(()) } else { Err("Telegram session ended. Sign in again.") }
                    }
                    auth => challenge(sink, &vault, id, auth, method, &api).await?,
                },
                update => state.update(sink, update).await?,
            },
            Some(request) = rx.recv(), if ready => match request {
                Request::Logout => match td::log_out(id).await {
                    Ok(()) => logout = true,
                    Err(error) => report(sink, error).await?,
                },
                other => state.command(sink, id, other).await?,
            },
            _ = tick.tick(), if ready => {
                state.publish(sink).await?;
                // Drain queued changes before requesting another page.
                if updates.is_empty()
                    && let Some(list) = lists.last()
                    && let Err(error) = td::load_chats(Some(list.clone()), 100, id).await
                {
                    if error.code != 429 { lists.pop(); }
                    if error.code != 404 { report(sink,error).await?; }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(embed_telegram)]
    #[test]
    fn embedded_pair_works_without_runtime_environment() {
        assert!(
            parse_credentials(
                Some(env!("TELEGRAM_API_ID")),
                Some(env!("TELEGRAM_API_HASH"))
            )
            .is_ok()
        );
    }

    #[test]
    fn application_credentials_require_a_complete_valid_pair() {
        let hash = "a".repeat(32);
        assert!(parse_credentials(None, Some(&hash)).is_err());
        assert!(parse_credentials(Some("123"), None).is_err());
        assert!(parse_credentials(Some("-1"), Some(&hash)).is_err());
        assert!(parse_credentials(Some("123"), Some("wrong")).is_err());
        assert_eq!(parse_credentials(Some("123"), Some(&hash)).unwrap().0, 123);
    }

    #[tokio::test]
    async fn restore_does_not_start_a_new_telegram_login() {
        let mailbox = syna::messaging::Looper::new(8, || {});
        let account = ACCOUNTS[0];
        let sink = Sink {
            session: Session {
                account,
                generation: 1,
            },
            address: mailbox.messenger(),
        };
        let vault = vault::Vault::open(account, false).await.unwrap().unwrap();
        let api = (1, Secret::new("synthetic".into()));
        let result = challenge(
            &sink,
            &vault,
            0,
            Auth::WaitPhoneNumber,
            Login::Restore,
            &api,
        )
        .await;
        assert!(result.is_err());
        assert!(!mailbox.pending());
    }

    #[test]
    fn short_history_pages_continue_until_the_cursor_stops() {
        let mut h = History::default();
        for page in [vec![90], vec![87], vec![86, 82, 80]] {
            h.advance(page.into_iter());
            assert!(!h.exhausted);
        }
        assert_eq!(h.cursor, 80);
        h.advance([80].into_iter());
        assert!(h.exhausted);
    }

    #[tokio::test]
    async fn edit_and_delete_apply_to_the_right_chat_and_ignore_cache_eviction() {
        let mailbox = syna::messaging::Looper::new(8, || {});
        let sink = Sink {
            session: Session {
                account: ACCOUNTS[0],
                generation: 1,
            },
            address: mailbox.messenger(),
        };
        let mut state = State::default();
        for room in [-1, 2] {
            state
                .history
                .entry(room)
                .or_default()
                .messages
                .insert(7, Message::text(7, "before"));
        }
        let edit = Update::MessageContent(t::UpdateMessageContent {
            chat_id: -1,
            message_id: 7,
            new_content: e::MessageContent::MessageText(t::MessageText {
                text: t::FormattedText {
                    text: "after".into(),
                    entities: vec![],
                },
                link_preview: None,
                link_preview_options: None,
            }),
        });
        state.update(&sink, edit).await.unwrap();
        let delete = |from_cache: bool| {
            Update::DeleteMessages(t::UpdateDeleteMessages {
                chat_id: -1,
                message_ids: vec![7],
                is_permanent: !from_cache,
                from_cache,
            })
        };
        state.update(&sink, delete(true)).await.unwrap();
        assert_eq!(state.history[&-1].messages[&7].body.summary(), "after");
        state.update(&sink, delete(false)).await.unwrap();
        assert!(state.history[&-1].messages.is_empty());
        assert_eq!(state.history[&2].messages[&7].body.summary(), "before");
    }

    #[test]
    fn login_burst_preserves_order_and_does_not_block_another_client() {
        let mut routes = Routes::default();
        let mut first = routes.subscribe(1);
        let mut second = routes.subscribe(2);
        let ready = || {
            Update::AuthorizationState(t::UpdateAuthorizationState {
                authorization_state: Auth::Ready,
            })
        };

        // While the first account is awaiting a TDLib reply, its initial
        // sync can run ahead of the consumer by more than 4096 updates.
        for id in 1..=5000 {
            routes.dispatch(
                1,
                Update::ChatReadInbox(t::UpdateChatReadInbox {
                    chat_id: 42,
                    last_read_inbox_message_id: id,
                    unread_count: 0,
                }),
            );
        }
        routes.dispatch(1, ready());
        routes.dispatch(2, ready());
        assert_eq!(*second.try_recv().unwrap(), ready());

        for id in 1..=5000 {
            let Update::ChatReadInbox(update) = *first.try_recv().unwrap() else {
                panic!("unexpected update at {id}");
            };
            assert_eq!(update.last_read_inbox_message_id, id);
        }
        assert_eq!(*first.try_recv().unwrap(), ready());
        drop(first);
        routes.dispatch(1, ready());
        assert!(!routes.clients.contains_key(&1));
        assert!(routes.clients.contains_key(&2));
    }

    #[tokio::test]
    async fn two_clients_route_updates_and_close_independently_before_auth() {
        let (a, mut first) = Client::new();
        let (b, mut second) = Client::new();
        td::set_log_verbosity_level(0, a.0).await.unwrap();
        let (x, y) = tokio::join!(
            td::get_authorization_state(a.0),
            td::get_authorization_state(b.0)
        );
        for state in [x, y] {
            assert!(matches!(state.unwrap(), Auth::WaitTdlibParameters));
        }
        for rx in [&mut first, &mut second] {
            while !matches!(*rx.recv().await.unwrap(), Update::AuthorizationState(_)) {}
        }
        td::close(a.0).await.unwrap();
        assert!(matches!(
            td::get_authorization_state(b.0).await.unwrap(),
            Auth::WaitTdlibParameters
        ));
        td::close(b.0).await.unwrap();
    }
}
