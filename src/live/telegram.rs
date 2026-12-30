//! Each account has its own Grammers sender pool and encrypted local store.
mod cards;
mod login;
mod lookup;
mod store;
use super::*;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use grammers_client::{
    Client, InvocationError, SenderPool,
    message::{InputMessage, InputReactions, Message as Native},
    peer::{Dialog, Peer},
    sender::UpdatesConfiguration,
    tl::{self, enums as e, functions as f, types as t},
    update::Update,
};
use grammers_session::{
    Session as _,
    types::{PeerId, PeerInfo, PeerKind, PeerRef},
};
#[cfg(test)]
pub(super) use login::SETUP;
pub(super) use login::{Login, credentials};
use serde::{Deserialize, Serialize};
use store::Store;

const DB: &str = "Unable to open or save the local Telegram database";
const NETWORK: &str = "Telegram unavailable. Check your connection and retry.";
const EXPIRED: &str = "Telegram session expired. Sign in again.";
const PAGE: usize = 50;
fn local(id: PeerId) -> u64 {
    id.bot_api_dialog_id_unchecked() as u64
}
fn failure(err: InvocationError) -> &'static str {
    match err {
        InvocationError::Rpc(e) if e.code == 401 => EXPIRED,
        InvocationError::Rpc(e) if e.code == 420 => {
            "Telegram rate limit. Wait before trying again."
        }
        InvocationError::Rpc(_) => {
            "Telegram rejected this action. Check permissions and try again."
        }
        _ => NETWORK,
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Chat {
    peer: PeerRef,
    listing: Listing,
    last: u64,
}
impl Chat {
    fn new(dialog: Dialog, index: usize) -> Option<Self> {
        let e::Dialog::Dialog(d) = &dialog.raw else {
            return None;
        };
        let peer = dialog.peer_ref();
        let mut flags = Vec::new();
        let writable = match dialog.peer() {
            Peer::User(user) => {
                if matches!(&user.raw,e::User::User(u) if u.contact) {
                    flags.push("contact");
                }
                if user.is_bot() {
                    flags.push("bot");
                }
                !matches!(&user.raw,e::User::User(u) if u.deleted)
            }
            Peer::Channel(c) => {
                flags.push("channel");
                c.raw.creator || c.admin_rights().is_some_and(|r| r.post_messages)
            }
            Peer::Group(g) => {
                flags.push("group");
                match &g.raw {
                    e::Chat::Channel(c) => {
                        !c.left
                            && (c.creator
                                || c.admin_rights.is_some()
                                || !restricted(&c.banned_rights)
                                    && !restricted(&c.default_banned_rights))
                    }
                    e::Chat::Chat(c) => {
                        !c.left
                            && !c.deactivated
                            && (c.creator
                                || c.admin_rights.is_some()
                                || !restricted(&c.default_banned_rights))
                    }
                    _ => false,
                }
            }
            _ => false,
        };
        if d.pinned {
            flags.push("pinned");
        }
        if d.folder_id == Some(1) {
            flags.push("archived");
        }
        let e::PeerNotifySettings::Settings(n) = &d.notify_settings;
        if n.mute_until.is_some_and(|t| {
            t as i64
                > std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64
        }) {
            flags.push("muted");
        }
        let id = local(peer.id);
        let last = dialog.last_message.as_ref().map(cards::project);
        let listing = Listing {
            local: id,
            name: dialog.peer().name().unwrap_or("Telegram").into(),
            preview: last
                .as_ref()
                .map(|m| m.body.summary().to_owned())
                .unwrap_or_default(),
            access: if writable {
                Access::Member
            } else {
                Access::ReadOnly
            },
            unread: d.unread_count.max(i32::from(d.unread_mark)).max(0) as u32,
            avatar: match dialog.peer() {
                Peer::User(u) => u.photo().map(|p| p.photo_id as u64),
                Peer::Channel(c) => c.photo().map(|p| p.photo_id as u64),
                Peer::Group(g) => g.photo().map(|p| p.photo_id as u64),
                Peer::Community(c) => c.photo().map(|p| p.photo_id as u64),
            },
            rank: if d.pinned {
                i64::MAX - index as i64
            } else {
                last.as_ref().map_or(0, |m| m.timestamp * 1000)
            },
            folders: vec![],
            meta: search::Metadata {
                native: (id as i64).to_string(),
                handle: dialog
                    .peer()
                    .usernames()
                    .into_iter()
                    .map(|s| format!("@{s}"))
                    .collect::<Vec<_>>()
                    .join(" "),
                flags: flags.join(" "),
                ..Default::default()
            },
        };
        Some(Self {
            peer,
            listing,
            last: d.top_message as u64,
        })
    }
}
fn restricted(rights: &Option<e::ChatBannedRights>) -> bool {
    matches!(rights,Some(e::ChatBannedRights::Rights(r)) if r.send_messages||r.send_plain||r.view_messages)
}

#[derive(Default, Serialize, Deserialize)]
struct History {
    messages: BTreeMap<u64, Message>,
    exhausted: bool,
}
impl History {
    fn merge(&mut self, offset: u64, batch: Vec<Message>) {
        // A full refresh is authoritative inside its returned ID interval.
        let floor = batch.iter().map(|m| m.id).min().unwrap_or(0);
        let full = batch.len() == PAGE;
        self.messages
            .retain(|&id, _| (offset != 0 && id >= offset) || (full && id < floor));
        for m in batch {
            self.messages.insert(m.id, m);
        }
        self.exhausted = !full;
    }
    fn snapshot(&self) -> Self {
        let limit = PAGE * 4;
        Self {
            messages: self
                .messages
                .iter()
                .rev()
                .take(limit)
                .map(|(&id, m)| (id, m.clone()))
                .collect(),
            exhausted: self.exhausted && self.messages.len() <= limit,
        }
    }
    fn notice(&self, room: u64) -> Notice {
        Notice::History {
            local: room,
            messages: self.messages.values().cloned().collect(),
            more: !self.exhausted,
        }
    }
}
struct State {
    client: Client,
    store: Arc<Store>,
    chats: BTreeMap<u64, Chat>,
    history: BTreeMap<u64, History>,
    inbox_dirty: bool,
    filters: Vec<e::DialogFilter>,
    photos: tokio::task::JoinSet<()>,
}
impl State {
    fn peer(&self, id: u64) -> Result<PeerRef> {
        self.chats
            .get(&id)
            .map(|c| c.peer)
            .ok_or("Chat no longer available")
    }
    fn listings(&self) -> Vec<Listing> {
        self.chats.values().map(|c| c.listing.clone()).collect()
    }
    async fn publish(&mut self, sink: &Sink) -> Result<()> {
        self.apply_folders();
        self.inbox_dirty = false;
        self.store.put("inbox", &self.chats).await.map_err(|_| DB)?;
        sink.emit(Notice::Rooms(self.listings())).await
    }
    fn stored(&self, room: u64) -> Result<History> {
        Ok(self
            .store
            .get(&format!("history/{room}"))
            .map_err(|_| DB)?
            .unwrap_or_default())
    }
    async fn cached(&mut self, sink: &Sink, room: u64) -> Result<()> {
        if !self.history.contains_key(&room) {
            let h = self.stored(room)?;
            if !h.messages.is_empty() {
                sink.emit(h.notice(room)).await?;
            }
            self.history.insert(room, h);
        }
        Ok(())
    }
    async fn save(&self, sink: &Sink, room: u64) -> Result<()> {
        let h = &self.history[&room];
        self.store
            .put(&format!("history/{room}"), &h.snapshot())
            .await
            .map_err(|_| DB)?;
        sink.emit(h.notice(room)).await
    }
    async fn page(
        &mut self,
        sink: &Sink,
        room: u64,
        older: bool,
        around: Option<u64>,
    ) -> Result<()> {
        let peer = self.peer(room)?;
        self.cached(sink, room).await?;
        let offset = if let Some(id) = around {
            id + PAGE as u64 / 2
        } else if older {
            self.history[&room]
                .messages
                .keys()
                .next()
                .copied()
                .unwrap_or_default()
        } else {
            0
        };
        let mut iter = self
            .client
            .iter_messages(peer)
            .offset_id(offset as i32)
            .limit(PAGE);
        let mut batch = vec![];
        while let Some(m) = iter.next().await.map_err(failure)? {
            batch.push(cards::project(&m));
        }
        let h = self.history.get_mut(&room).unwrap();
        if around.is_some() {
            for m in batch {
                h.messages.insert(m.id, m);
            }
        } else {
            h.merge(offset, batch);
        }
        self.save(sink, room).await
    }
    async fn upsert(&mut self, sink: &Sink, room: u64, m: Message, new: bool) -> Result<()> {
        let Some(chat) = self.chats.get_mut(&room) else {
            return Ok(());
        };
        let top = m.id >= chat.last;
        if top {
            if new && !m.own && m.id > chat.last {
                chat.listing.unread = chat.listing.unread.saturating_add(1);
            }
            chat.last = m.id;
            chat.listing.preview = m.body.summary().to_owned();
            if !chat.listing.meta.flags.contains("pinned") {
                chat.listing.rank = m.timestamp * 1000;
            }
        }
        if let Some(h) = self.history.get_mut(&room) {
            h.messages.insert(m.id, m);
            self.save(sink, room).await?;
        } else {
            let mut h = self.stored(room)?;
            if top || h.messages.contains_key(&m.id) {
                h.messages.insert(m.id, m);
                self.store
                    .put(&format!("history/{room}"), &h.snapshot())
                    .await
                    .map_err(|_| DB)?;
            }
        }
        self.inbox_dirty |= top;
        Ok(())
    }
    async fn remove(&mut self, sink: &Sink, room: u64, ids: &[i32]) -> Result<()> {
        let mut cached;
        let loaded = self.history.contains_key(&room);
        let h = if let Some(h) = self.history.get_mut(&room) {
            h
        } else {
            cached = self.stored(room)?;
            &mut cached
        };
        let old = h.messages.len();
        for id in ids {
            h.messages.remove(&(*id as u64));
        }
        let mut changed = false;
        if let Some(chat) = self.chats.get_mut(&room)
            && ids.contains(&(chat.last as i32))
        {
            chat.last = h.messages.keys().next_back().copied().unwrap_or_default();
            chat.listing.preview = h
                .messages
                .values()
                .next_back()
                .map(|m| m.body.summary().to_owned())
                .unwrap_or_default();
            changed = true;
        }
        if old != h.messages.len() {
            if loaded {
                self.save(sink, room).await?;
            } else {
                self.store
                    .put(&format!("history/{room}"), h)
                    .await
                    .map_err(|_| DB)?;
            }
        }
        if changed {
            self.publish(sink).await?
        }
        Ok(())
    }
    async fn refetch(&mut self, sink: &Sink, room: u64, id: u64) -> Result<()> {
        let peer = self.peer(room)?;
        if let Some(m) = self
            .client
            .get_messages_by_id(peer, &[id as i32])
            .await
            .map_err(failure)?
            .pop()
            .flatten()
        {
            self.upsert(sink, room, cards::project(&m), false).await?
        }
        Ok(())
    }
    async fn command(&mut self, sink: &Sink, request: Request) -> Result<()> {
        match request {
            Request::Lookup(req) => {
                return sink
                    .emit(Notice::Matches(
                        req.generation,
                        self.lookup(sink.session, req).await,
                    ))
                    .await;
            }
            Request::Folder(generation, op) => {
                let reply = self.folder(sink.session, op).await;
                if reply.is_ok() {
                    self.publish(sink).await?;
                }
                return sink.emit(Notice::Matches(generation, reply)).await;
            }
            Request::Open(room) => self.page(sink, room, false, None).await?,
            Request::Older(room) => self.page(sink, room, true, None).await?,
            Request::Around(room, id) => self.page(sink, room, false, Some(id)).await?,
            Request::Read(room) => {
                self.client
                    .mark_as_read(self.peer(room)?)
                    .await
                    .map_err(failure)?;
                if let Some(c) = self.chats.get_mut(&room)
                    && c.listing.unread != 0
                {
                    c.listing.unread = 0;
                    self.publish(sink).await?;
                }
            }
            Request::Send {
                room,
                key,
                text,
                parent,
            } => {
                let input = InputMessage::new()
                    .text(text)
                    .reply_to(parent.map(|n| n as i32));
                match self.client.send_message(self.peer(room)?, input).await {
                    Ok(m) => {
                        sink.receipt(room, key, Some(m.id() as u64), Delivery::Confirmed)
                            .await?;
                        self.upsert(sink, room, cards::project(&m), true).await?;
                    }
                    Err(err) => {
                        let state = if matches!(err, InvocationError::Rpc(_)) {
                            Delivery::Failed
                        } else {
                            Delivery::Review
                        };
                        sink.receipt(room, key, None, state).await?;
                        return Err(failure(err));
                    }
                }
            }
            Request::Forward { from, id, to } => {
                let forwarded = self
                    .client
                    .forward_messages(self.peer(to)?, &[id as i32], self.peer(from)?)
                    .await
                    .map_err(failure)?;
                let m = forwarded
                    .into_iter()
                    .flatten()
                    .next()
                    .ok_or("Telegram did not forward this message")?;
                self.upsert(sink, to, cards::project(&m), true).await?;
            }
            Request::Edit { room, id, text } => {
                self.client
                    .edit_message(self.peer(room)?, id as i32, text)
                    .await
                    .map_err(failure)?;
                self.refetch(sink, room, id).await?;
            }
            Request::Delete { room, id } => {
                self.client
                    .delete_messages(self.peer(room)?, &[id as i32])
                    .await
                    .map_err(failure)?;
                self.remove(sink, room, &[id as i32]).await?;
            }
            Request::React {
                room,
                id,
                remove,
                emoji,
            } => {
                // Telegram replaces the entire set. Preserve other chosen
                // emoji when undoing one reaction or adding another.
                let current = self
                    .history
                    .get(&room)
                    .and_then(|h| h.messages.get(&id))
                    .ok_or("Message no longer available")?;
                let reaction = cards::reactions(current, emoji, remove);
                self.client
                    .send_reactions(self.peer(room)?, id as i32, reaction)
                    .await
                    .map_err(failure)?;
                self.refetch(sink, room, id).await?;
            }
            Request::Vote { room, id, answers } => {
                let options = answers
                    .iter()
                    .map(|s| URL_SAFE_NO_PAD.decode(s))
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(|_| "Invalid poll answer")?;
                self.client
                    .invoke(&f::messages::SendVote {
                        peer: self.peer(room)?.into(),
                        msg_id: id as i32,
                        options,
                    })
                    .await
                    .map_err(failure)?;
                self.refetch(sink, room, id).await?;
            }
            Request::Photo(photo) => {
                let Ok(peer) = self.peer(photo.room) else {
                    return sink
                        .emit(Notice::Photo(photo.generation, Err(photo::MISSING)))
                        .await;
                };
                self.photos
                    .spawn(photo.telegram(sink.clone(), self.client.clone(), peer));
            }
            _ => {}
        }
        Ok(())
    }
}

impl State {
    async fn refresh(&mut self, sink: &Sink) -> Result<()> {
        self.refresh_folders().await?;
        let mut dialogs = self.client.iter_dialogs();
        let mut next = BTreeMap::new();
        while let Some(d) = dialogs.next().await.map_err(failure)? {
            if let Some(chat) = Chat::new(d, next.len()) {
                next.insert(chat.listing.local, chat);
                if next.len() == PAGE && self.chats.is_empty() {
                    self.chats.clone_from(&next);
                    self.publish(sink).await?;
                }
            }
        }
        for id in self.chats.keys().filter(|id| !next.contains_key(id)) {
            self.history.remove(id);
            if self
                .store
                .get::<History>(&format!("history/{id}"))
                .map_err(|_| DB)?
                .is_some()
            {
                self.store
                    .put(&format!("history/{id}"), &History::default())
                    .await
                    .map_err(|_| DB)?;
            }
        }
        self.chats = next;
        self.publish(sink).await
    }
    async fn update(&mut self, sink: &Sink, update: Update) -> Result<()> {
        match update {
            Update::NewMessage(m) | Update::MessageEdited(m) => {
                let id = local(m.peer_id());
                if !self.chats.contains_key(&id) {
                    self.refresh(sink).await?;
                }
                self.upsert(sink, id, cards::project(&m), true).await?;
            }
            Update::MessageDeleted(d) => {
                // Channel IDs have their own message number space.
                let rooms = self
                    .chats
                    .iter()
                    .filter(|(_, c)| match d.channel_id() {
                        Some(channel) => c.peer.id == PeerId::channel_unchecked(channel),
                        None => c.peer.id.kind() != PeerKind::Channel,
                    })
                    .map(|(&id, _)| id)
                    .collect::<Vec<_>>();
                for room in rooms {
                    self.remove(sink, room, d.messages()).await?;
                }
            }
            Update::Raw(r) => match r.raw {
                e::Update::MessageReactions(m) => {
                    let id = local(m.peer.into());
                    if self.history.contains_key(&id) {
                        self.refetch(sink, id, m.msg_id as u64).await?;
                    }
                }
                e::Update::MessagePoll(m) => {
                    if let (Some(peer), Some(id)) = (m.peer, m.msg_id) {
                        let room = local(peer.into());
                        if self.history.contains_key(&room) {
                            self.refetch(sink, room, id as u64).await?;
                        }
                    }
                }
                e::Update::DialogFilter(_)
                | e::Update::DialogFilterOrder(_)
                | e::Update::DialogFilters => {
                    self.refresh_folders().await?;
                    self.publish(sink).await?;
                }
                e::Update::ReadHistoryInbox(r) => {
                    self.unread(sink, local(r.peer.into()), r.still_unread_count)
                        .await?
                }
                e::Update::ReadChannelInbox(r) => {
                    self.unread(
                        sink,
                        local(PeerId::channel_unchecked(r.channel_id)),
                        r.still_unread_count,
                    )
                    .await?
                }
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }
    async fn unread(&mut self, sink: &Sink, id: u64, n: i32) -> Result<()> {
        if let Some(chat) = self.chats.get_mut(&id) {
            chat.listing.unread = n.max(0) as u32;
            self.publish(sink).await?;
        }
        Ok(())
    }
}

struct Connection(Client);
impl Drop for Connection {
    fn drop(&mut self) {
        self.0.disconnect();
    }
}

async fn connect(
    state: &mut State,
    sink: &Sink,
    vault: &mut vault::Vault,
    method: Login,
    api: &(i32, Secret),
    mut incoming: mpsc::Receiver<grammers_session::updates::UpdatesLike>,
    mut rx: mpsc::Receiver<Request>,
) -> Result<()> {
    let restoring = matches!(method, Login::Restore);
    if restoring && !state.chats.is_empty() {
        sink.emit(Notice::Ready(Some(state.listings()))).await?;
        sink.emit(Notice::Connection(false)).await?;
    }
    // Cached history stays readable while the account reconnects.
    let client = state.client.clone();
    let check = async {
        loop {
            match client.is_authorized().await {
                Ok(ok) => return Ok(ok),
                Err(err) if !restoring => return Err(failure(err)),
                Err(_) => tokio::time::sleep(Duration::from_secs(4)).await,
            }
        }
    };
    tokio::pin!(check);
    let authorized = loop {
        tokio::select! {
            result = &mut check => break result?,
            Some(req) = rx.recv(), if restoring => match req {
                Request::Open(room) | Request::Older(room) => state.cached(sink, room).await?,
                Request::Send { room, key, .. } => {
                    sink.receipt(room, key, None, Delivery::Failed).await?
                }
                Request::Lookup(req) => sink.emit(Notice::Matches(req.generation, Err(NETWORK))).await?,
                Request::Photo(p) => sink.emit(Notice::Photo(p.generation, Err(NETWORK))).await?,
                _ => sink.emit(Notice::Status(NETWORK)).await?,
            }
        }
    };
    if !authorized {
        // Never reuse a previous user's cached history for a new sign-in.
        if restoring || vault.session.is_some() {
            return Err(EXPIRED);
        }
        login::sign_in(&client, &state.store, &mut incoming, sink, api, method).await?;
    }
    let me = client.get_me().await.map_err(failure)?;
    let reference = me.to_ref().await.map_err(|_| DB)?.ok_or(NETWORK)?;
    state
        .store
        .cache_peer(PeerInfo::User {
            id: me.id().bare_id_unchecked(),
            auth: Some(reference.auth),
            bot: Some(false),
            is_self: Some(true),
        })
        .await
        .map_err(|_| DB)?;
    if vault.session.is_none() {
        vault.session = Some("grammers-v1".into());
        vault.save().await?;
    }
    sink.emit(Notice::Ready(None)).await?;
    sink.emit(Notice::Connection(true)).await?;
    state.refresh(sink).await?;
    for room in state.history.keys().copied().collect::<Vec<_>>() {
        if state.chats.contains_key(&room) {
            state.page(sink, room, false, None).await?;
        }
    }
    let mut updates = client
        .stream_updates(incoming, UpdatesConfiguration { catch_up: true })
        .await
        .map_err(|_| NETWORK)?;
    updates.sync_update_state().await.map_err(|_| DB)?;
    let mut checkpoint = tokio::time::Instant::now();
    let mut publish = tokio::time::interval(Duration::from_millis(150));
    publish.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut dialogs = tokio::time::interval(Duration::from_secs(180));
    dialogs.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    dialogs.tick().await;
    loop {
        // Grammers can await peer persistence after taking a batch off the wire.
        // Keep that future alive when a timer or a UI command wins the race.
        let update = {
            let next = updates.next();
            tokio::pin!(next);
            loop {
                let result = tokio::select! {
                    update = &mut next => break update.map_err(failure)?,
                    request = rx.recv() => match request {
                        None => return Err("Disconnected"),
                        Some(Request::Logout) => match client.sign_out().await {
                            Ok(_) => return Ok(()),
                            Err(e) => Err(failure(e)),
                        },
                        Some(req) => state.command(sink, req).await,
                    },
                    _ = publish.tick(), if state.inbox_dirty => state.publish(sink).await,
                    _ = dialogs.tick() => state.refresh(sink).await,
                    Some(_) = state.photos.join_next() => Ok(()),
                };
                report(sink, result).await?;
            }
        };
        report(sink, state.update(sink, update).await).await?;
        if checkpoint.elapsed() >= Duration::from_secs(15) {
            if state.inbox_dirty {
                state.publish(sink).await?;
            }
            updates.sync_update_state().await.map_err(|_| DB)?;
            checkpoint = tokio::time::Instant::now();
        }
    }
}

async fn report(sink: &Sink, result: Result<()>) -> Result<()> {
    match result {
        Err(EXPIRED | DB | "Window closed") => result,
        Err(message) => sink.emit(Notice::Status(message)).await,
        Ok(()) => Ok(()),
    }
}

pub async fn run(
    sink: &Sink,
    mut vault: vault::Vault,
    method: Login,
    rx: mpsc::Receiver<Request>,
) -> Result<()> {
    let api = credentials()?;
    let path = vault.path()?.join("telegram.redb");
    if matches!(method, Login::Restore) && !path.is_file() {
        return Err("Saved Telegram database is missing. Sign in again.");
    }
    let key = Secret::new(vault.key.clone());
    let db_path = path.clone();
    let store = Arc::new(
        tokio::task::spawn_blocking(move || Store::open(&db_path, &key))
            .await
            .map_err(|_| DB)?
            .map_err(|_| DB)?,
    );
    let chats = store.get("inbox").map_err(|_| DB)?.unwrap_or_default();
    let params = grammers_client::sender::ConnectionParams {
        app_version: format!("Uvvy {}", env!("CARGO_PKG_VERSION")),
        updates_channel_capacity: std::num::NonZeroUsize::new(4096).unwrap(),
        ..Default::default()
    };
    let SenderPool {
        runner,
        handle,
        updates,
    } = SenderPool::with_configuration(store.clone(), api.0, params);
    let connection = Connection(Client::new(handle));
    let task = tokio::spawn(runner.run());
    let mut state = State {
        client: connection.0.clone(),
        store,
        chats,
        history: BTreeMap::new(),
        inbox_dirty: false,
        filters: vec![],
        photos: tokio::task::JoinSet::new(),
    };
    let result = Box::pin(connect(
        &mut state, sink, &mut vault, method, &api, updates, rx,
    ))
    .await;
    state.photos.shutdown().await;
    drop(state);
    drop(connection);
    let _ = task.await;
    if result.is_ok() || result == Err(EXPIRED) {
        vault.clear().await?;
        std::fs::remove_file(path).map_err(|_| DB)?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closing_the_window_stops_the_telegram_runner() {
        let mut app = Inbox::new().unwrap();
        app.enable_live().unwrap();
        let mut window = host::Window::new(app, || {});
        let live = window.app.live.as_mut().unwrap();
        let account = ACCOUNTS[0];
        let (tx, _rx) = mpsc::channel(8);
        let (cancel, stop) = oneshot::channel();
        live.links.insert(
            account,
            Link {
                session: Session {
                    account,
                    generation: 1,
                },
                tx,
                ready: true,
                restoring: false,
                status: "",
                cancel: Some(cancel),
            },
        );
        let (done, finish) = std::sync::mpsc::channel();
        live.runtime.spawn(async move {
            let SenderPool {
                runner,
                handle,
                updates: _updates,
            } = SenderPool::new(
                Arc::new(grammers_session::storages::MemorySession::default()),
                1,
            );
            let connection = Connection(Client::new(handle));
            let running = tokio::spawn(runner.run());
            stop.await.unwrap();
            drop(connection);
            running.await.unwrap();
            done.send(()).unwrap();
        });
        let mut clipboard = host::MemoryClipboard::default();
        for event in [Event::CloseRequested, Event::Closing] {
            window.event(event, Duration::ZERO, &mut clipboard);
        }
        finish.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    #[tokio::test]
    async fn cached_channel_and_messages_survive_a_restart() {
        let path = std::env::temp_dir().join(format!("uvvy-{}.redb", uuid::Uuid::new_v4()));
        let peer = PeerRef {
            id: PeerId::channel_unchecked(78),
            auth: Default::default(),
        };
        let room = local(peer.id);
        let chat = Chat {
            peer,
            listing: Listing {
                local: room,
                name: "test".into(),
                preview: "hello".into(),
                access: Access::ReadOnly,
                unread: 2,
                rank: 5,
                avatar: None,
                folders: vec!["News".into()],
                meta: search::Metadata::default(),
            },
            last: 90,
        };
        let mut history = History::default();
        history.merge(0, vec![Message::text(90, "hello")]);
        let key = format!("history/{room}");
        let store = Store::open(&path, "test").unwrap();
        store
            .put("inbox", &BTreeMap::from([(room, chat)]))
            .await
            .unwrap();
        store.put(&key, &history.snapshot()).await.unwrap();
        drop(store);
        let store = Store::open(&path, "test").unwrap();
        let chats = store.get::<BTreeMap<u64, Chat>>("inbox").unwrap().unwrap();
        assert_eq!(chats[&room].peer, peer);
        assert_eq!(chats[&room].listing.folders, ["News"]);
        let restored = store.get::<History>(&key).unwrap().unwrap();
        assert_eq!(restored.messages[&90].body.summary(), "hello");
        drop(store);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn cancelling_an_account_stops_only_its_sender_pool() {
        let create = || {
            let SenderPool {
                runner,
                handle,
                updates,
            } = SenderPool::new(
                Arc::new(grammers_session::storages::MemorySession::default()),
                1,
            );
            (
                Connection(Client::new(handle)),
                tokio::spawn(runner.run()),
                updates,
            )
        };
        let (a, first, _a) = create();
        let (b, second, _b) = create();
        drop(a);
        tokio::time::timeout(Duration::from_secs(2), first)
            .await
            .unwrap()
            .unwrap();
        assert!(!second.is_finished());
        drop(b);
        tokio::time::timeout(Duration::from_secs(2), second)
            .await
            .unwrap()
            .unwrap();
    }
    #[test]
    fn refreshing_history_removes_deleted_messages_and_bounds_disk_state() {
        let mut h = History::default();
        let page = |a: u64, b: u64| (a..=b).map(|id| Message::text(id, "test")).collect();
        for end in (1..=6).rev().map(|n| n * 50) {
            h.merge(if end == 300 { 0 } else { end + 1 }, page(end - 49, end));
        }
        assert_eq!(h.messages.len(), 300);
        let cached = h.snapshot();
        assert_eq!(cached.messages.len(), 200);
        assert_eq!(cached.messages.keys().next(), Some(&101));
        h.merge(
            0,
            page(252, 301)
                .into_iter()
                .filter(|m| m.id != 275)
                .chain([Message::text(251, "edited")])
                .collect(),
        );
        assert!(!h.messages.contains_key(&275));
        assert_eq!(h.messages[&251].body.summary(), "edited");
        assert_eq!(h.messages.len(), 300);
    }
}
