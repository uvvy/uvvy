use super::*;
use search::{
    FolderChange, Hit, Lookup, Page,
    Scope::{self, *},
    Target,
};
const DENIED: &str = "List unavailable or access denied";
const LIMIT: usize = 100;
fn title(t: &e::TextWithEntities) -> &str {
    let e::TextWithEntities::Entities(v) = t;
    &v.text
}
fn info(filter: &e::DialogFilter) -> (i32, &str) {
    match filter {
        e::DialogFilter::Filter(v) => (v.id, title(&v.title)),
        e::DialogFilter::Chatlist(v) => (v.id, title(&v.title)),
        e::DialogFilter::Default => (0, "All chats"),
    }
}
fn same(peer: PeerRef, input: &e::InputPeer) -> bool {
    !matches!(input, e::InputPeer::Empty) && PeerRef::from(input).id == peer.id
}
fn member(chat: &Chat, filter: &e::DialogFilter) -> bool {
    let contains = |list: &[e::InputPeer]| list.iter().any(|p| same(chat.peer, p));
    let v = match filter {
        e::DialogFilter::Filter(v) => v,
        e::DialogFilter::Chatlist(v) => {
            return contains(&v.include_peers) || contains(&v.pinned_peers);
        }
        _ => return false,
    };
    if contains(&v.exclude_peers) {
        return false;
    }
    if contains(&v.include_peers) || contains(&v.pinned_peers) {
        return true;
    }
    let flags = &chat.listing.meta.flags;
    if (v.exclude_archived && flags.contains("archived"))
        || (v.exclude_read && chat.listing.unread == 0)
        || (v.exclude_muted && flags.contains("muted"))
    {
        return false;
    }
    if flags.contains("bot") {
        v.bots
    } else if flags.contains("channel") {
        v.broadcasts
    } else if flags.contains("group") {
        v.groups
    } else if flags.contains("contact") {
        v.contacts
    } else {
        v.non_contacts
    }
}
fn toggle(v: &mut t::DialogFilter, peer: PeerRef, add: bool) {
    v.include_peers.retain(|p| !same(peer, p));
    v.exclude_peers.retain(|p| !same(peer, p));
    v.pinned_peers.retain(|p| !same(peer, p));
    if add {
        v.include_peers.push(peer.into())
    } else if v.groups || v.contacts || v.non_contacts || v.broadcasts || v.bots {
        v.exclude_peers.push(peer.into());
    }
}
fn name(text: String) -> e::TextWithEntities {
    t::TextWithEntities {
        text,
        entities: vec![],
    }
    .into()
}
impl State {
    pub(super) async fn refresh_folders(&mut self) -> Result<()> {
        let e::messages::DialogFilters::Filters(r) = self
            .client
            .invoke(&f::messages::GetDialogFilters {})
            .await
            .map_err(failure)?;
        self.filters = r.filters;
        Ok(())
    }
    pub(super) fn apply_folders(&mut self) {
        for chat in self.chats.values_mut() {
            let mut folders = vec![];
            if chat.listing.meta.flags.contains("archived") {
                folders.push("Archive".into());
            }
            for filter in &self.filters {
                if member(chat, filter) {
                    folders.push(info(filter).1.into());
                }
            }
            chat.listing.folders = folders;
        }
    }
    fn folder_page(&self, s: Session) -> Page {
        let hits = self
            .filters
            .iter()
            .filter_map(|f| {
                let (id, title) = info(f);
                (id != 0).then(|| {
                    Hit::new(
                        Target::Folder(s, id, title.into()),
                        title,
                        "Telegram folder",
                    )
                })
            })
            .collect();
        Page {
            hits,
            next: String::new(),
        }
    }
    pub(super) async fn folder(&mut self, s: Session, op: FolderChange) -> search::Reply {
        self.refresh_folders().await?;
        let filter = match op {
            FolderChange::Create(chat, text) => {
                let id = (2..=255)
                    .find(|&id| !self.filters.iter().any(|f| info(f).0 == id))
                    .ok_or(DENIED)?;
                Some(e::DialogFilter::Filter(t::DialogFilter {
                    id,
                    title: name(text),
                    pinned_peers: vec![],
                    include_peers: vec![self.peer(chat)?.into()],
                    exclude_peers: vec![],
                    contacts: false,
                    non_contacts: false,
                    groups: false,
                    broadcasts: false,
                    bots: false,
                    exclude_read: false,
                    exclude_archived: false,
                    exclude_muted: false,
                    title_noanimate: false,
                    color: None,
                    emoticon: None,
                }))
            }
            FolderChange::Earlier(id) => {
                let mut order = self.filters.iter().map(|f| info(f).0).collect::<Vec<_>>();
                let i = order.iter().position(|v| *v == id).ok_or(DENIED)?;
                let before = (0..i)
                    .rev()
                    .find(|&n| order[n] != 0)
                    .ok_or("Already first")?;
                order.swap(before, i);
                if !self
                    .client
                    .invoke(&f::messages::UpdateDialogFiltersOrder { order })
                    .await
                    .map_err(failure)?
                {
                    return Err(DENIED);
                }
                None
            }
            FolderChange::Rename(id, _) | FolderChange::Toggle(id, _) => {
                let mut f = self
                    .filters
                    .iter()
                    .find(|f| info(f).0 == id)
                    .cloned()
                    .ok_or(DENIED)?;
                match op {
                    FolderChange::Rename(_, text) => match &mut f {
                        e::DialogFilter::Filter(v) => v.title = name(text),
                        e::DialogFilter::Chatlist(v) => v.title = name(text),
                        _ => return Err(DENIED),
                    },
                    FolderChange::Toggle(_, room) => {
                        let chat = self.chats.get(&room).ok_or(DENIED)?;
                        let add = !member(chat, &f);
                        match &mut f {
                            e::DialogFilter::Filter(v) => toggle(v, chat.peer, add),
                            e::DialogFilter::Chatlist(v) => {
                                v.pinned_peers.retain(|p| !same(chat.peer, p));
                                v.include_peers.retain(|p| !same(chat.peer, p));
                                if add {
                                    v.include_peers.push(chat.peer.into())
                                }
                            }
                            _ => return Err(DENIED),
                        }
                    }
                    _ => unreachable!(),
                }
                Some(f)
            }
        };
        if let Some(filter) = filter
            && !self
                .client
                .invoke(&f::messages::UpdateDialogFilter {
                    id: info(&filter).0,
                    filter: Some(filter),
                })
                .await
                .map_err(failure)?
        {
            return Err(DENIED);
        }
        self.refresh_folders().await?;
        Ok(self.folder_page(s))
    }
    fn person(
        &self,
        s: Session,
        scope: Scope,
        user: &grammers_client::peer::User,
        role: &str,
    ) -> Hit {
        let id = local(user.id());
        let target = if self.chats.contains_key(&id) {
            Target::Chat(Conversation {
                session: s,
                local: id,
            })
        } else {
            Target::Item(s, scope, format!("user/{id}"))
        };
        let mut hit = Hit::new(
            target,
            user.full_name(),
            user.username().map(|n| format!("@{n}")).unwrap_or_default(),
        );
        hit.role = role.into();
        hit
    }
    fn message_hit(&self, s: Session, msg: &Native) -> Hit {
        let id = local(msg.peer_id());
        let m = cards::project(msg);
        let chat = self.chats.get(&id).map_or("", |c| &c.listing.name);
        let mut h = Hit::new(
            Target::Message(
                Conversation {
                    session: s,
                    local: id,
                },
                m.id,
            ),
            m.body.summary(),
            format!("{chat} · {}", m.sender),
        );
        h.sender = m.sender;
        h.timestamp = m.timestamp;
        h.thread = m.thread_root.or(Some(m.id));
        h.media = m.media;
        h
    }
    pub(super) async fn lookup(&self, s: Session, req: Lookup) -> search::Reply {
        let mut page = Page::default();
        let kind = req.scope;
        let offset = req.cursor.parse::<usize>().unwrap_or_default();
        let text = req.text;
        let room = || self.peer(req.room.ok_or(DENIED)?);
        if text.is_empty() && matches!(kind, All | Chats | History | Messages | Emoji) {
            return Err("Enter a search word or hashtag");
        }
        if matches!(kind, All | Chats | Contacts) && offset == 0 {
            let users = if text.is_empty() {
                match self
                    .client
                    .invoke(&f::contacts::GetContacts { hash: 0 })
                    .await
                    .map_err(failure)?
                {
                    e::contacts::Contacts::Contacts(c) => c.users,
                    _ => vec![],
                }
            } else {
                let e::contacts::Found::Found(found) = self
                    .client
                    .invoke(&f::contacts::Search {
                        q: text.clone(),
                        limit: LIMIT as i32,
                        broadcasts: false,
                        bots: false,
                    })
                    .await
                    .map_err(failure)?;
                if kind != Contacts {
                    for raw in found.chats {
                        let chat = Peer::from_raw(&self.client, raw);
                        let id = local(chat.id());
                        if self.chats.contains_key(&id) {
                            page.hits.push(Hit::new(
                                Target::Chat(Conversation {
                                    session: s,
                                    local: id,
                                }),
                                chat.name().unwrap_or("Telegram"),
                                chat.username().unwrap_or_default(),
                            ));
                        }
                    }
                }
                found.users
            };
            for raw in users {
                if kind == Contacts && !matches!(&raw,e::User::User(u) if u.contact) {
                    continue;
                }
                let user = grammers_client::peer::User::from_raw(&self.client, raw);
                page.hits.push(self.person(s, Contacts, &user, "contact"));
            }
        }
        match kind {
            All | Messages | History => {
                // Global pagination also needs the peer and rate. Let Grammers retain
                // all three cursors while advancing to the requested result window.
                let mut global = self.client.search_all_messages().query(&text);
                let mut scoped = if kind == History {
                    Some(self.client.search_messages(room()?).query(&text))
                } else {
                    None
                };
                for i in 0..offset + LIMIT {
                    let Some(m) = (if let Some(iter) = &mut scoped {
                        iter.next().await
                    } else {
                        global.next().await
                    })
                    .map_err(failure)?
                    else {
                        break;
                    };
                    if i >= offset {
                        page.hits.push(self.message_hit(s, &m));
                    }
                    if i + 1 == offset + LIMIT {
                        page.next = (i + 1).to_string();
                    }
                }
            }
            Folders => return Ok(self.folder_page(s)),
            Members | Admins | Banned => {
                use grammers_client::peer::Role;
                let mut iter = self.client.iter_participants(room()?);
                if kind == Admins {
                    iter = iter.filter(e::ChannelParticipantsFilter::ChannelParticipantsAdmins);
                }
                if kind == Banned {
                    iter = iter.filter(e::ChannelParticipantsFilter::ChannelParticipantsKicked(
                        t::ChannelParticipantsKicked { q: String::new() },
                    ));
                }
                let mut count = 0;
                while let Some(p) = iter.next().await.map_err(failure)? {
                    let role = match p.role {
                        Role::Creator(_) | Role::Admin(_) => "admin",
                        Role::Banned(_) => "banned",
                        _ => "member",
                    };
                    if kind == Admins && role != "admin" || kind == Banned && role != "banned" {
                        continue;
                    }
                    count += 1;
                    if count > offset {
                        page.hits.push(self.person(s, kind, &p.user, role));
                    }
                    if count == offset + LIMIT {
                        page.next = count.to_string();
                        break;
                    }
                }
            }
            Blocked => {
                let (users, next) = match self
                    .client
                    .invoke(&f::contacts::GetBlocked {
                        my_stories_from: false,
                        offset: offset as i32,
                        limit: LIMIT as i32,
                    })
                    .await
                    .map_err(failure)?
                {
                    e::contacts::Blocked::Blocked(b) => (b.users, None),
                    e::contacts::Blocked::Slice(b) => {
                        let end = offset + b.blocked.len();
                        (
                            b.users,
                            (end > offset && end < b.count as usize).then_some(end),
                        )
                    }
                };
                if let Some(n) = next {
                    page.next = n.to_string();
                }
                for raw in users {
                    let user = grammers_client::peer::User::from_raw(&self.client, raw);
                    page.hits.push(self.person(s, kind, &user, "blocked"));
                }
            }
            Stickers | Gifs => {
                let docs = if kind == Gifs {
                    match self
                        .client
                        .invoke(&f::messages::GetSavedGifs { hash: 0 })
                        .await
                        .map_err(failure)?
                    {
                        e::messages::SavedGifs::Gifs(g) => g.gifs,
                        _ => vec![],
                    }
                } else if text.is_empty() {
                    match self
                        .client
                        .invoke(&f::messages::GetRecentStickers {
                            attached: false,
                            hash: 0,
                        })
                        .await
                        .map_err(failure)?
                    {
                        e::messages::RecentStickers::Stickers(v) => v.stickers,
                        _ => vec![],
                    }
                } else {
                    match self
                        .client
                        .invoke(&f::messages::SearchStickers {
                            emojis: false,
                            q: text.clone(),
                            emoticon: String::new(),
                            lang_code: vec!["en".into()],
                            offset: offset as i32,
                            limit: LIMIT as i32,
                            hash: 0,
                        })
                        .await
                        .map_err(failure)?
                    {
                        e::messages::FoundStickers::Stickers(v) => {
                            page.next = v.next_offset.map(|n| n.to_string()).unwrap_or_default();
                            v.stickers
                        }
                        _ => vec![],
                    }
                };
                for raw in docs {
                    let e::Document::Document(doc) = raw else {
                        continue;
                    };
                    let mut h = Hit::new(
                        Target::Item(s, kind, doc.id.to_string()),
                        if kind == Gifs { "GIF" } else { "Sticker" },
                        "Telegram",
                    );
                    for attr in doc.attributes {
                        match attr {
                            e::DocumentAttribute::Sticker(v) => {
                                h.title = format!("{} Sticker", v.alt);
                                h.pack = match v.stickerset {
                                    e::InputStickerSet::ShortName(n) => n.short_name,
                                    e::InputStickerSet::Id(id) => id.id.to_string(),
                                    _ => String::new(),
                                };
                            }
                            e::DocumentAttribute::Filename(v) if kind == Gifs => {
                                h.title = v.file_name
                            }
                            _ => {}
                        }
                    }
                    if text.is_empty() {
                        h.flags = "recent".into();
                    }
                    page.hits.push(h);
                }
            }
            Chats | Contacts | Emoji | Saved => {}
        }
        Ok(page)
    }
}

#[test]
fn dynamic_folder_membership_preserves_unrelated_pins() {
    let p = PeerId::user_unchecked(1).to_ambient_ref();
    let other = PeerId::user_unchecked(2).to_ambient_ref();
    let mut f = t::DialogFilter {
        id: 2,
        title: name("Test".into()),
        contacts: true,
        non_contacts: false,
        groups: false,
        broadcasts: false,
        bots: false,
        exclude_muted: false,
        exclude_read: false,
        exclude_archived: false,
        title_noanimate: false,
        emoticon: None,
        color: None,
        pinned_peers: vec![other.into(), p.into()],
        include_peers: vec![],
        exclude_peers: vec![],
    };
    toggle(&mut f, p, false);
    assert_eq!(f.pinned_peers.len(), 1);
    assert!(same(p, &f.exclude_peers[0]));
    toggle(&mut f, p, true);
    assert!(f.exclude_peers.is_empty());
    assert!(same(p, &f.include_peers[0]));
}
