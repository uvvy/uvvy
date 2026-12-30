mod cards;
mod login;

use super::*;
use domain::Body;

use futures_util::StreamExt;
use matrix_sdk::{
    Client, Room, RoomState, SessionChange,
    config::SyncSettings,
    room::edit::EditedContent,
    ruma::{
        OwnedEventId, OwnedRoomId, OwnedTransactionId,
        api::client::receipt::create_receipt::v3::ReceiptType,
        events::{
            MessageLikeEventType,
            room::message::{
                RoomMessageEventContent as Text, RoomMessageEventContentWithoutRelation as Reply,
            },
        },
    },
    send_queue::RoomSendQueueUpdate as Sent,
};
use matrix_sdk_ui::timeline::{
    LatestEventValue, RoomExt, Timeline, TimelineEventItemId, TimelineItemContent,
};
use tokio::sync::watch;

pub(super) const SYNCING: &str = "Syncing Matrix chats…";
const UNAVAILABLE: &str = "Matrix request failed. Check membership and connectivity.";
const VERIFY: &str = "Verification incomplete. Check your other device.";

async fn verify(client: &Client, sink: &Sink) -> Result<()> {
    use matrix_sdk::encryption::verification::{SasState, VerificationRequestState as Step};
    let identity = client
        .encryption()
        .get_user_identity(client.user_id().ok_or(VERIFY)?)
        .await
        .map_err(|_| VERIFY)?
        .ok_or(VERIFY)?;
    let request = identity.request_verification().await.map_err(|_| VERIFY)?;
    sink.emit(Notice::Status("Accept verification on your trusted device"))
        .await?;
    let mut changes = request.changes();
    let sas = loop {
        match changes.next().await.ok_or(VERIFY)? {
            Step::Ready { .. } => {
                break request
                    .start_sas()
                    .await
                    .map_err(|_| VERIFY)?
                    .ok_or(VERIFY)?;
            }
            Step::Transitioned { verification } => {
                let sas = verification.sas().ok_or(VERIFY)?;
                sas.accept().await.map_err(|_| VERIFY)?;
                break sas;
            }
            Step::Cancelled(_) => return Err(VERIFY),
            _ => {}
        }
    };
    let mut changes = sas.changes();
    while let Some(step) = changes.next().await {
        match step {
            SasState::KeysExchanged {
                decimals: (a, b, c),
                ..
            } => {
                let answer = sink
                    .ask(
                        "Enter the three verification numbers from your trusted device",
                        true,
                    )
                    .await?;
                if answer.split_whitespace().collect::<String>() != format!("{a}{b}{c}") {
                    let _ = sas.cancel().await;
                    return Err("Verification numbers did not match");
                }
                sas.confirm().await.map_err(|_| VERIFY)?;
            }
            SasState::Done { .. } => return Ok(()),
            SasState::Cancelled(_) => break,
            _ => {}
        }
    }
    Err(VERIFY)
}

fn body(content: &TimelineItemContent) -> Body {
    cards::project(content, None)
}

// Event IDs are opaque and unordered. Allocate session-local handles and
// preserve the SDK's timeline order separately from those handles.
#[derive(Default)]
struct Ids<T> {
    values: Vec<T>,
    handles: BTreeMap<T, u64>,
}
impl<T: Clone + Ord> Ids<T> {
    fn new() -> Self {
        Self {
            values: vec![],
            handles: BTreeMap::new(),
        }
    }
    fn intern(&mut self, value: T) -> u64 {
        *self.handles.entry(value.clone()).or_insert_with(|| {
            self.values.push(value);
            self.values.len() as u64
        })
    }
    fn get(&self, local: u64) -> Result<T> {
        self.values
            .get(local.wrapping_sub(1) as usize)
            .cloned()
            .ok_or(UNAVAILABLE)
    }
}

use matrix_sdk::ruma::events::room::{MediaSource, message::MessageType};

// Only use a thumbnail for non-image attachments. Never treat a full
// video or arbitrary file as an image when the viewer opens.
fn preview_sources(content: &TimelineItemContent) -> Option<(MediaSource, Option<MediaSource>)> {
    if let Some(sticker) = content.as_sticker() {
        let s = sticker.content();
        return Some((s.source.clone().into(), s.info.thumbnail_source.clone()));
    }
    let thumb = match content.as_message()?.msgtype() {
        MessageType::Image(m) => {
            return Some((
                m.source.clone(),
                m.info.as_ref().and_then(|i| i.thumbnail_source.clone()),
            ));
        }
        MessageType::Video(m) => m.info.as_ref()?.thumbnail_source.clone()?,
        MessageType::File(m) => m.info.as_ref()?.thumbnail_source.clone()?,
        _ => return None,
    };
    Some((thumb.clone(), Some(thumb)))
}

struct Feed {
    user: matrix_sdk::ruma::OwnedUserId,
    timeline: Timeline,
    more: bool,
    watcher: tokio::task::JoinHandle<()>,
}
fn avatar_key(uri: &str) -> u64 {
    u64::from_le_bytes(
        blake3::hash(uri.as_bytes()).as_bytes()[..8]
            .try_into()
            .unwrap(),
    )
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.watcher.abort();
    }
}
struct State {
    rooms: Ids<OwnedRoomId>,
    events: Ids<OwnedEventId>,
    feeds: BTreeMap<u64, Feed>,
    pending: BTreeMap<OwnedTransactionId, (u64, u64)>,
    changed: mpsc::Sender<u64>,
    encrypted: BTreeSet<u64>,
}

impl State {
    fn new(changed: mpsc::Sender<u64>) -> Self {
        Self {
            changed,
            rooms: Ids::new(),
            events: Ids::new(),
            pending: BTreeMap::new(),
            feeds: BTreeMap::new(),
            encrypted: BTreeSet::new(),
        }
    }
    async fn initial_rooms(
        &mut self,
        client: &Client,
        refresh: &mut watch::Receiver<()>,
    ) -> Result<Vec<Listing>> {
        // An empty local store is inconclusive until the first successful
        // sync. The receiver predates sync, so an early completion is retained.
        let cached = self.listings(client).await;
        if !cached.is_empty() {
            return Ok(cached);
        }
        refresh.changed().await.map_err(|_| UNAVAILABLE)?;
        Ok(self.listings(client).await)
    }

    async fn listings(&mut self, client: &Client) -> Vec<Listing> {
        let mut list = vec![];
        let rooms = client.rooms();
        let mut spaces = BTreeMap::<String, Vec<String>>::new();
        for space in rooms
            .iter()
            .filter(|r| r.is_space() && r.state() == RoomState::Joined)
        {
            use matrix_sdk::ruma::events::space::child::SpaceChildEventContent;
            let name = space
                .display_name()
                .await
                .map(|n| n.to_string())
                .unwrap_or_else(|_| space.room_id().to_string());
            let group = format!("Space · {name}");
            spaces
                .entry(space.room_id().to_string())
                .or_default()
                .push(group.clone());
            if let Ok(children) = space
                .get_state_events_static::<SpaceChildEventContent>()
                .await
            {
                for raw in children {
                    if let Ok(matrix_sdk::deserialized_responses::SyncOrStrippedState::Sync(event)) =
                        raw.deserialize()
                        && event
                            .as_original()
                            .is_some_and(|event| !event.content.via.is_empty())
                    {
                        spaces
                            .entry(event.state_key().to_string())
                            .or_default()
                            .push(group.clone());
                    }
                }
            }
        }
        for room in rooms {
            let access = match room.state() {
                RoomState::Invited => Access::Invited,
                RoomState::Joined => {
                    if room.power_levels_or_default().await.user_can_send_message(
                        room.own_user_id(),
                        MessageLikeEventType::RoomMessage,
                    ) {
                        Access::Member
                    } else {
                        Access::ReadOnly
                    }
                }
                _ => continue,
            };
            let local = self.rooms.intern(room.room_id().to_owned());
            if room.encryption_state().is_encrypted() {
                self.encrypted.insert(local);
            }
            let name = room
                .display_name()
                .await
                .map(|s| s.to_string())
                .unwrap_or_else(|_| room.room_id().to_string());
            let preview = match RoomExt::latest_event(&room).await {
                LatestEventValue::Remote { content, .. }
                | LatestEventValue::Local { content, .. } => body(&content).summary().to_owned(),
                _ => String::new(),
            };
            list.push(Listing {
                avatar: room.avatar_url().map(|uri| avatar_key(uri.as_str())),
                local,
                name,
                preview,
                access,
                unread: room.num_unread_messages().min(u32::MAX as u64) as u32,
                rank: room
                    .latest_event_timestamp()
                    .map_or(0, |t| u64::from(t.0) as i64),
                meta: search::Metadata {
                    native: room.room_id().to_string(),
                    handle: room
                        .canonical_alias()
                        .map(|a| a.to_string())
                        .unwrap_or_default(),
                    flags: format!(
                        "{} {}",
                        if room.is_favourite() { "favorite" } else { "" },
                        if matches!(
                            room.user_defined_notification_mode().await,
                            Some(matrix_sdk::notification_settings::RoomNotificationMode::Mute)
                        ) {
                            "muted"
                        } else {
                            ""
                        }
                    ),
                    ..Default::default()
                },
                folders: room
                    .tags()
                    .await
                    .ok()
                    .flatten()
                    .into_iter()
                    .flat_map(|t| t.into_keys().map(|t| format!("Tag · {t}")))
                    .chain(spaces.remove(room.room_id().as_str()).unwrap_or_default())
                    .collect(),
            });
        }
        let joined: BTreeSet<_> = list
            .iter()
            .filter(|l| l.access != Access::Invited)
            .map(|l| l.local)
            .collect();
        self.feeds.retain(|local, _| joined.contains(local));
        list
    }
    async fn history(&mut self, local: u64, sink: &Sink) -> Result<()> {
        let Some(feed) = self.feeds.get(&local) else {
            return Ok(());
        };
        let mut messages = vec![];
        for item in feed.timeline.items().await {
            let Some(event) = item.as_event() else {
                continue;
            };
            let Some(id) = event.event_id() else { continue };
            let native = id.to_string();
            let id = self.events.intern(id.to_owned());
            let mut message = Message::text(id, "");
            message.native = native;
            message.timestamp = (u64::from(event.timestamp().0) / 1000) as i64;
            if let Some(content) = event.content().as_message() {
                message.media = match content.msgtype() {
                    MessageType::Image(image) => {
                        message.dimensions = image.info.as_ref().and_then(|i| {
                            Some((
                                u32::try_from(u64::from(i.width?)).ok()?,
                                u32::try_from(u64::from(i.height?)).ok()?,
                            ))
                        });
                        "photo"
                    }
                    MessageType::Audio(_) => "audio",
                    MessageType::Video(_) => "video",
                    MessageType::File(_) => "file",
                    _ => "text",
                }
                .into();
            }
            if let Some((source, thumbnail)) = preview_sources(event.content()) {
                message.has_photo = true;
                if event.content().is_sticker() {
                    message.media = "sticker".into();
                }
                // Compare sources across same-event edits without exposing URLs or keys to the UI.
                let data = zeroize::Zeroizing::new(
                    serde_json::to_vec(&(source, thumbnail)).map_err(|_| UNAVAILABLE)?,
                );
                message.media_id =
                    u64::from_le_bytes(blake3::hash(&data).as_bytes()[..8].try_into().unwrap());
            }
            message.own = event.is_own();
            message.sender = if message.own {
                "You".into()
            } else {
                event.sender().to_string()
            };
            message.body = cards::project(event.content(), Some(&feed.user));
            if event.content().is_poll() {
                message.media = "poll".into();
            }
            message.reactions = event
                .reactions()
                .iter()
                .map(|(key, senders)| crate::rich::Reaction {
                    emoji: key.to_string(),
                    count: senders.len(),
                    mine: senders.contains_key(&feed.user),
                    peers: vec![],
                })
                .collect();
            message.reply_to = event
                .content()
                .in_reply_to()
                .map(|r| self.events.intern(r.event_id));
            message.thread_root = event.content().thread_root().map(|r| self.events.intern(r));
            messages.push(message);
        }
        sink.emit(Notice::History {
            local,
            messages,
            more: feed.more,
        })
        .await
    }

    async fn open(&mut self, local: u64, room: &Room, sink: &Sink) -> Result<()> {
        if room.state() == RoomState::Invited {
            return Ok(());
        }
        if let std::collections::btree_map::Entry::Vacant(slot) = self.feeds.entry(local) {
            let timeline = Box::pin(room.timeline()).await.map_err(|_| UNAVAILABLE)?;
            let (items, mut updates) = timeline.subscribe().await;
            let tx = self.changed.clone();
            let watcher = tokio::spawn(async move {
                while updates.next().await.is_some() {
                    if tx.send(local).await.is_err() {
                        break;
                    }
                }
            });
            let feed = slot.insert(Feed {
                user: room.own_user_id().to_owned(),
                timeline,
                more: true,
                watcher,
            });
            if items.is_empty() {
                feed.more = !feed
                    .timeline
                    .paginate_backwards(40)
                    .await
                    .map_err(|_| "History unavailable. Reopen to retry.")?;
            }
        }
        self.history(local, sink).await
    }

    async fn check_encryption(&mut self, room: &Room, local: u64) -> Result<()> {
        let encryption = room
            .latest_encryption_state()
            .await
            .map_err(|_| "Cannot confirm room encryption")?;
        if encryption.is_encrypted() {
            self.encrypted.insert(local);
        }
        if encryption.is_unknown()
            || (!encryption.is_encrypted() && self.encrypted.contains(&local))
        {
            return Err("Cannot confirm room encryption");
        }
        Ok(())
    }

    async fn send(
        &mut self,
        room: &Room,
        local: u64,
        text: String,
        parent: Option<u64>,
    ) -> Result<OwnedTransactionId> {
        self.check_encryption(room, local).await?;
        let timeline = &self.feeds.get(&local).ok_or(UNAVAILABLE)?.timeline;
        let handle = match parent {
            Some(parent) => {
                timeline
                    .send_reply(Reply::text_plain(text), self.events.get(parent)?)
                    .await
            }
            None => timeline.send(Text::text_plain(text).into()).await,
        }
        .map_err(|_| "Cannot queue Matrix message")?;
        Ok(handle.transaction_id().to_owned())
    }
    async fn queue_update(&mut self, update: Sent, sink: &Sink) -> Result<()> {
        match update {
            Sent::SentEvent {
                transaction_id,
                event_id,
            } => {
                if let Some((local, key)) = self.pending.remove(&transaction_id) {
                    let id = self.events.intern(event_id);
                    sink.receipt(local, key, Some(id), Delivery::Confirmed)
                        .await?;
                    self.history(local, sink).await?;
                }
            }
            Sent::SendError { transaction_id, .. } => {
                if let Some(&(local, key)) = self.pending.get(&transaction_id) {
                    sink.receipt(local, key, None, Delivery::Review).await?;
                }
                sink.emit(Notice::Status(
                    "Matrix send failed. Check connection and device trust.",
                ))
                .await?;
            }
            _ => {}
        }
        Ok(())
    }

    async fn command(&mut self, client: &Client, sink: &Sink, request: Request) -> Result<()> {
        let room = |local| client.get_room(&self.rooms.get(local)?).ok_or(UNAVAILABLE);
        match request {
            Request::Lookup(req) => {
                return sink
                    .emit(Notice::Matches(
                        req.generation,
                        self.lookup(client, sink.session, req).await,
                    ))
                    .await;
            }
            Request::Around(..) | Request::Folder(..) => return Err(UNAVAILABLE),
            Request::Open(local) => self.open(local, &room(local)?, sink).await?,
            Request::Older(local) => {
                let feed = self.feeds.get_mut(&local).ok_or(UNAVAILABLE)?;
                let result = feed.timeline.paginate_backwards(40).await;
                if let Ok(end) = result {
                    feed.more = !end;
                }
                self.history(local, sink).await?;
                result.map_err(|_| "Matrix history unavailable. Try again.")?;
            }
            Request::Read(local) => {
                self.feeds
                    .get(&local)
                    .ok_or(UNAVAILABLE)?
                    .timeline
                    .mark_as_read(ReceiptType::Read)
                    .await
                    .map_err(|_| UNAVAILABLE)?;
            }
            Request::Send {
                room: local,
                key,
                text,
                parent,
            } => {
                let result = match room(local) {
                    Ok(room) => self.send(&room, local, text, parent).await,
                    Err(e) => Err(e),
                };
                match result {
                    Ok(tx) => {
                        self.pending.insert(tx, (local, key));
                    }
                    Err(e) => {
                        sink.receipt(local, key, None, Delivery::Failed).await?;
                        return Err(e);
                    }
                }
            }
            Request::Forward { .. } => return Err(UNAVAILABLE),
            Request::Photo(photo) if matches!(photo.generation, PhotoTarget::Avatar { .. }) => {
                if let Some(url) = room(photo.room)
                    .ok()
                    .and_then(|r| r.avatar_url())
                    .filter(|url| avatar_key(url.as_str()) == photo.id)
                {
                    photo.matrix(
                        sink.clone(),
                        client.clone(),
                        matrix_sdk::ruma::events::room::MediaSource::Plain(url),
                        None,
                    );
                } else {
                    sink.emit(Notice::Photo(photo.generation, Err(photo::MISSING)))
                        .await?;
                }
            }
            Request::Photo(photo) => {
                if let Ok(id) = self.events.get(photo.id)
                    && let Some(feed) = self.feeds.get(&photo.room)
                {
                    for item in feed.timeline.items().await {
                        if let Some(event) = item.as_event()
                            && event.event_id() == Some(id.as_ref())
                            && let Some((source, thumbnail)) = preview_sources(event.content())
                        {
                            photo.matrix(sink.clone(), client.clone(), source, thumbnail);
                            return Ok(());
                        }
                    }
                }
                sink.emit(Notice::Photo(photo.generation, Err(photo::MISSING)))
                    .await?;
            }
            Request::React {
                room: local,
                id,
                emoji,
                ..
            } => {
                self.check_encryption(&room(local)?, local).await?;
                self.feeds
                    .get(&local)
                    .ok_or(UNAVAILABLE)?
                    .timeline
                    .toggle_reaction(&TimelineEventItemId::EventId(self.events.get(id)?), &emoji)
                    .await
                    .map_err(|_| UNAVAILABLE)?;
            }
            Request::Vote {
                room: local,
                id,
                answers,
            } => {
                use matrix_sdk::ruma::events::poll::unstable_response::UnstablePollResponseEventContent;
                self.check_encryption(&room(local)?, local).await?;
                let response = UnstablePollResponseEventContent::new(answers, self.events.get(id)?);
                self.feeds
                    .get(&local)
                    .ok_or(UNAVAILABLE)?
                    .timeline
                    .send(response.into())
                    .await
                    .map_err(|_| UNAVAILABLE)?;
            }
            Request::Edit {
                room: local,
                id,
                text,
            } => {
                self.check_encryption(&room(local)?, local).await?;
                self.feeds
                    .get(&local)
                    .ok_or(UNAVAILABLE)?
                    .timeline
                    .edit(
                        &TimelineEventItemId::EventId(self.events.get(id)?),
                        EditedContent::RoomMessage(Reply::text_plain(text)),
                    )
                    .await
                    .map_err(|_| UNAVAILABLE)?;
            }
            Request::Delete { room: local, id } => {
                self.feeds
                    .get(&local)
                    .ok_or(UNAVAILABLE)?
                    .timeline
                    .redact(&TimelineEventItemId::EventId(self.events.get(id)?), None)
                    .await
                    .map_err(|_| UNAVAILABLE)?;
            }
            Request::Join(local) => {
                room(local)?
                    .join()
                    .await
                    .map_err(|_| "Cannot accept invitation")?;
            }
            Request::Verify | Request::Recover | Request::Logout => unreachable!(),
        }
        Ok(())
    }
}

async fn security_prompt(client: Client, sink: Sink, request: Request) -> Result<&'static str> {
    if matches!(request, Request::Recover) {
        let key = sink.ask("Matrix recovery key", true).await?;
        client
            .encryption()
            .recovery()
            .recover(&key)
            .await
            .map_err(|_| "Matrix key recovery failed")?;
        Ok("Keys recovered")
    } else {
        tokio::time::timeout(Duration::from_secs(300), verify(&client, &sink))
            .await
            .map_err(|_| VERIFY)??;
        Ok("Verified")
    }
}

async fn sync(client: &Client, sink: &Sink, changed: watch::Sender<()>) -> Result<()> {
    let mut settings = SyncSettings::default();
    let mut online = None;
    let mut delay = 1;
    loop {
        let response = client.sync_once(settings.clone()).await;
        if online != Some(response.is_ok()) {
            online = Some(response.is_ok());
            sink.emit(Notice::Connection(response.is_ok())).await?;
        }
        match response {
            Ok(sync) => {
                settings = settings.token(sync.next_batch);
                changed.send_replace(());
                delay = 1;
            }
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(delay)).await;
                delay = (delay * 2).min(60);
            }
        }
    }
}

async fn drive(
    client: &Client,
    sink: &Sink,
    mut rx: mpsc::Receiver<Request>,
    mut refresh: watch::Receiver<()>,
) -> Result<()> {
    let (changed, mut changes) = mpsc::channel(64);
    let mut state = State::new(changed);
    let mut queue = client.send_queue().subscribe();
    let mut list = state.initial_rooms(client, &mut refresh).await?;
    // Dismiss sign-in and mount the first rows in the same window turn.
    sink.emit(Notice::Ready(Some(list.clone()))).await?;
    // Keep sync, message delivery and logout responsive while the user
    // compares numbers on a second device. Dropping JoinSet cancels the prompt.
    let mut prompts = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            _ = refresh.changed() => {
                let latest = state.listings(client).await;
                if latest != list {
                    list = latest;
                    sink.emit(Notice::Rooms(list.clone())).await?;
                }
            }
            Some(local) = changes.recv() => state.history(local, sink).await?,
            update = queue.recv() => {
                let update = update.map_err(|_| "Matrix delivery events interrupted")?;
                state.queue_update(update.update, sink).await?;
            }
            Some(result) = prompts.join_next(), if !prompts.is_empty() => {
                let message = match result {
                    Ok(Ok(message) | Err(message)) => message,
                    Err(_) => VERIFY,
                };
                sink.emit(Notice::Status(message)).await?;
            }
            Some(request) = rx.recv() => match request {
                Request::Logout => {
                    if client.logout().await.is_ok() { return Ok(()) }
                    sink.emit(Notice::Status("Sign out failed. Try again.")).await?;
                }
                Request::Recover | Request::Verify => {
                    if prompts.is_empty() {
                        prompts.spawn(security_prompt(client.clone(), sink.clone(), request));
                    }
                }
                _ => if let Err(message) = state.command(client, sink, request).await {
                    sink.emit(Notice::Status(message)).await?;
                }
            }
        }
    }
}

pub async fn run(sink: &Sink, mut vault: vault::Vault, rx: mpsc::Receiver<Request>) -> Result<()> {
    let (client, mut session) = login::connect(sink, &mut vault).await?;
    let (changed, refresh) = watch::channel(());
    sink.emit(Notice::Status(SYNCING)).await?;
    let sync = sync(&client, sink, changed);
    let driver = drive(&client, sink, rx, refresh);
    tokio::pin!(sync, driver);
    loop {
        tokio::select! {
            result = &mut sync => return result,
            result = &mut driver => {
                result?;
                return vault.clear().await
            }
            change = session.recv() => match change {
                Ok(SessionChange::TokensRefreshed) => login::save(&client, &mut vault).await?,
                Ok(SessionChange::UnknownToken(_)) => {
                    vault.clear().await?;
                    return Err("Matrix session revoked. Sign in again.")
                }
                _ => return Err("Matrix session interrupted"),
            }
        }
    }
}

impl State {
    async fn lookup(
        &self,
        client: &Client,
        session: Session,
        request: search::Lookup,
    ) -> search::Reply {
        use matrix_sdk::{
            RoomMemberships,
            ruma::events::{StateEventType, ignored_user_list::IgnoredUserListEventContent},
        };
        use search::{Hit, Page, Scope::*, Target};
        let mut page = Page::default();
        let kind = request.scope;
        let denied = "Member list unavailable or permission denied";
        match kind {
            Members | Admins | Banned => {
                let room = client
                    .get_room(&self.rooms.get(request.room.ok_or(denied)?)?)
                    .ok_or(denied)?;
                let membership = if kind == Banned {
                    RoomMemberships::BAN
                } else {
                    RoomMemberships::JOIN
                };
                for member in room.members(membership).await.map_err(|_| denied)? {
                    let role = if kind == Banned {
                        "banned"
                    } else if member.can_send_state(StateEventType::RoomPowerLevels) {
                        "admin"
                    } else if member.can_ban() {
                        "moderator"
                    } else {
                        "member"
                    };
                    if kind == Admins && role != "admin" {
                        continue;
                    }
                    let handle = member.user_id().to_string();
                    let mut hit = Hit::new(
                        Target::Item(session, kind, handle.clone()),
                        member.display_name().unwrap_or(&handle),
                        format!("{role} · {handle}"),
                    );
                    hit.role = role.into();
                    page.hits.push(hit);
                }
            }
            Blocked => {
                if let Some(raw) = client
                    .account()
                    .account_data::<IgnoredUserListEventContent>()
                    .await
                    .map_err(|_| UNAVAILABLE)?
                {
                    for user in raw
                        .deserialize()
                        .map_err(|_| UNAVAILABLE)?
                        .ignored_users
                        .into_keys()
                    {
                        let mut hit = Hit::new(
                            Target::Item(session, kind, user.to_string()),
                            user.to_string(),
                            "blocked",
                        );
                        hit.role = "blocked".into();
                        page.hits.push(hit);
                    }
                }
            }
            Contacts | All => {
                if request.text.is_empty() {
                    return Err("Enter a directory search term");
                }
                let people = client
                    .search_users(&request.text, 100)
                    .await
                    .map_err(|_| UNAVAILABLE)?;
                for person in people.results {
                    let handle = person.user_id.to_string();
                    page.hits.push(Hit::new(
                        Target::Item(session, kind, handle.clone()),
                        person.display_name.unwrap_or_else(|| handle.clone()),
                        handle,
                    ));
                }
            }
            _ => return Err("Local only · use Older in This chat for history"),
        }
        Ok(page)
    }
}
