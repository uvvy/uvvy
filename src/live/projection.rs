use super::*;
use domain::{Connection, Room};

fn initials(name: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let mut parts = name
        .split_whitespace()
        .filter_map(|word| word.trim_start_matches(['@', '#']).graphemes(true).next());
    let first = parts.next().unwrap_or("?");
    if !first.starts_with(char::is_alphanumeric) {
        return first.to_owned();
    }
    let last = parts
        .rev()
        .find(|p| p.starts_with(char::is_alphanumeric))
        .unwrap_or("");
    format!("{first}{last}").to_uppercase()
}

#[test]
fn avatar_initials_preserve_graphemes_and_skip_handle_prefixes() {
    assert_eq!(initials("  @iris:server  "), "I");
    assert_eq!(initials("trail team news"), "TN");
    assert_eq!(initials("👩‍💻 Dev"), "👩‍💻");
    assert_eq!(initials("  "), "?");
}

impl Inbox {
    pub fn notice(&mut self, session: Session, event: Notice) {
        let Some(live) = &mut self.live else { return };
        if !live.accepts(session) {
            return;
        }
        let account = session.account;
        let link = live.links.get_mut(&account).unwrap();
        if link.cancel.is_none() && !matches!(event, Notice::End(_) | Notice::Vacant) {
            return;
        }
        let current_photo = self
            .gallery
            .current
            .filter(|(target, _)| self.flow.active == Some(*target) && target.session == session);
        match event {
            Notice::Photo(PhotoTarget::Avatar { room, serial }, result) => {
                self.timeline.dirty = true;
                live.avatars.finish(
                    Conversation {
                        session,
                        local: room,
                    },
                    serial,
                    result,
                );
            }
            Notice::Photo(PhotoTarget::Inline { id, serial }, result) => {
                if self
                    .flow
                    .active
                    .is_some_and(|target| target.session == session)
                    && self.timeline.previews.finish(id, serial, result)
                {
                    self.timeline.dirty = true;
                }
            }
            Notice::Download(PhotoTarget::Inline { .. } | PhotoTarget::Avatar { .. }, ..) => {}
            Notice::Photo(PhotoTarget::Viewer(token), result) => {
                if let Some((_, id)) = current_photo
                    && self.gallery.generation == token
                {
                    match result {
                        Ok(bitmap) => {
                            self.timeline.previews.cache_viewer_image(id, &bitmap);
                            self.timeline.dirty = true;
                            self.gallery.pixels = Some(bitmap);
                            self.gallery.status.clear();
                        }
                        Err(error) => self.gallery.status = error.into(),
                    }
                }
            }
            Notice::Download(PhotoTarget::Viewer(token), received, total) => {
                if current_photo.is_some() && self.gallery.generation == token {
                    self.gallery.status =
                        if let Some(percent) = received.saturating_mul(100).checked_div(total) {
                            format!("Downloading {}% · Esc to cancel", percent.min(100))
                        } else {
                            format!("Downloading {} KiB · Esc to cancel", received / 1024)
                        };
                }
            }
            Notice::Namespace(name) => {
                self.finder.namespaces.insert(session, name);
            }
            Notice::Matches(generation, reply) => self.finder.receive(session, generation, reply),
            Notice::Status(text) => {
                link.status = text;
                if live.prompts.get(&account).is_some_and(Prompt::closed) {
                    live.prompts.remove(&account);
                }
            }
            Notice::Prompt(prompt) => {
                let refresh = matches!(prompt, Prompt::Scan(_))
                    && matches!(live.prompts.get(&account), Some(Prompt::Scan(_)));
                live.prompts.insert(account, prompt);
                if !refresh {
                    if !live.open || !live.prompts.contains_key(&ACCOUNTS[live.slot]) {
                        live.panel.confirm = None;
                        live.slot = ACCOUNTS.iter().position(|a| *a == account).unwrap();
                    }
                    live.open = true;
                }
            }
            Notice::Ready(rooms) => {
                live.prompts.remove(&account);
                link.ready = true;
                let account_state = &mut self
                    .accounts
                    .store
                    .streams
                    .get_mut(&session)
                    .unwrap()
                    .account;
                let connection = account_state.connection.get_or_insert(Connection::Online);
                link.status = if *connection == Connection::Offline {
                    "Reconnecting…"
                } else {
                    "Connected"
                };
                if !link.restoring && ACCOUNTS[live.slot] == account {
                    live.open = false;
                }
                link.restoring = false;
                self.dirty = true;
                if let Some(rooms) = rooms {
                    self.listings(session, rooms);
                }
            }
            Notice::Connection(online) => {
                let status = if online {
                    Connection::Online
                } else {
                    Connection::Offline
                };
                self.accounts
                    .store
                    .streams
                    .get_mut(&session)
                    .unwrap()
                    .account
                    .connection = Some(status);
                link.status = if !online {
                    "Reconnecting…"
                } else if !link.ready && account.adapter == "matrix" {
                    matrix::SYNCING
                } else {
                    "Connected"
                };
                if online && self.flow.active.is_some_and(|id| id.session == session) {
                    self.timeline.previews.failed.clear();
                    self.timeline.dirty = true;
                }
                for chat in self
                    .chats
                    .values_mut()
                    .filter(|chat| chat.target.session == session)
                {
                    chat.offline = !online;
                }
                self.dirty = true;
            }
            Notice::End(_) | Notice::Vacant => {
                live.links.remove(&account);
                live.prompts.remove(&account);
                if let Notice::End(status) = event {
                    live.status.insert(account, status);
                }
                live.more.retain(|c, _| c.session != session);
                if live
                    .editing
                    .as_ref()
                    .is_some_and(|(id, _, _)| id.session == session)
                {
                    live.editing = None;
                }
                if ACCOUNTS[live.slot] == account {
                    live.panel.confirm = None;
                }
                // Failed and unused slots can finish on either side of a successful
                // restore. Never cover that inbox or interrupt an interactive login.
                if live.links.is_empty() && !live.open && !self.finder.open() {
                    live.slot = ACCOUNTS
                        .iter()
                        .position(|id| live.status.contains_key(id))
                        .unwrap_or(0);
                    live.open = true;
                }
                if self
                    .forward
                    .as_ref()
                    .is_some_and(|f| f.from.session == session)
                {
                    self.forward = None;
                }
                self.remove_live(session, &BTreeSet::new());
                self.accounts.remove(session);
                self.finder.forget(session);
            }
            Notice::Rooms(rooms) => self.listings(session, rooms),
            Notice::History {
                local,
                messages,
                more,
            } => {
                let id = Conversation { session, local };
                live.more.insert(id, more);
                let Some(room) = self.accounts.store.room_mut(id) else {
                    return;
                };
                let old = room.order.last().copied();
                let first = room.order.is_empty();
                let follow = self.timeline.end() && self.flow.search.is_none();
                room.order = messages.iter().map(|m| m.id).collect();
                let previous = std::mem::replace(
                    &mut room.messages,
                    messages.into_iter().map(|m| (m.id, m)).collect(),
                );
                // Matrix can edit an event in place without changing its local revision.
                let unchanged = |key: &u64| {
                    previous
                        .get(key)
                        .zip(room.messages.get(key))
                        .is_some_and(|(a, b)| {
                            a.body == b.body
                                && a.media == b.media
                                && a.has_photo == b.has_photo
                                && a.media_id == b.media_id
                                && a.album == b.album
                                && a.revision == b.revision
                                && a.native == b.native
                        })
                };
                if let Some(state) = self.flow.rooms.get_mut(&id) {
                    state.revealed.retain(|key, _| unchanged(key));
                }
                if self.flow.active == Some(id) {
                    self.timeline.previews.retain(unchanged);
                    self.timeline.dirty = true;
                    if current_photo.is_some_and(|(_, key)| !unchanged(&key)) {
                        self.gallery.close();
                    }
                }
                let appended = old.is_some()
                    && room.order.last().copied() != old
                    && room.order.iter().any(|k| Some(*k) == old);
                let unread = (room.unread > 0)
                    .then(|| {
                        room.order
                            .iter()
                            .rev()
                            .nth(room.unread as usize - 1)
                            .copied()
                    })
                    .flatten();
                let row = self.accounts.rows[&id];
                let chat = self.chats.get_mut(&row).unwrap();
                chat.preview = room.preview().to_owned();
                self.dirty = true;
                if self.flow.active == Some(id) {
                    let state = self.flow.rooms.get_mut(&id).unwrap();
                    if first {
                        state.unread = unread;
                    }
                    if appended && !follow {
                        state.newer = state.newer.saturating_add(1);
                    }
                    self.refresh_thread();
                    if first && self.flow.search.is_none() {
                        if let Some(key) = unread {
                            self.timeline.select_message(key);
                        } else {
                            self.timeline.list.apply(ListAction::Last);
                        }
                    } else if appended && follow {
                        self.timeline.list.apply(ListAction::Last);
                    }
                    if let Some((target, msg)) = self.finder.jump
                        && target == id
                        && self
                            .accounts
                            .store
                            .room(id)
                            .unwrap()
                            .messages
                            .contains_key(&msg)
                    {
                        self.finder.jump = None;
                        self.select_message(id, msg);
                    }
                }
            }
            Notice::Receipt {
                local,
                key,
                id,
                state,
            } => {
                let target = Conversation { session, local };
                let Some(send) = self
                    .flow
                    .rooms
                    .get_mut(&target)
                    .and_then(|r| r.sends.iter_mut().find(|s| s.key == key))
                else {
                    return;
                };
                if send.status == Delivery::Confirmed {
                    return;
                }
                send.status = state;
                send.receipt = id;
                if self.flow.active == Some(target) {
                    self.refresh_thread();
                }
            }
        }
    }

    fn remove_live(&mut self, session: Session, keep: &BTreeSet<u64>) {
        let gone = |id: Conversation| id.session == session && !keep.contains(&id.local);
        if self.flow.active.is_some_and(gone) {
            self.close_thread();
        }
        let live = self.live.as_mut().unwrap();
        live.more.retain(|id, _| !gone(*id));
        if live.editing.as_ref().is_some_and(|(id, _, _)| gone(*id)) {
            live.editing = None;
        }
        self.chats.retain(|key, chat| {
            if !gone(chat.target) {
                return true;
            }
            live.ranks.remove(key);
            live.avatars.set_source(chat.target, None);
            self.finder.metadata.remove(&chat.target);
            self.accounts.rows.remove(&chat.target);
            self.accounts
                .store
                .streams
                .get_mut(&session)
                .unwrap()
                .account
                .rooms
                .remove(&chat.target.local);
            self.flow.rooms.remove(&chat.target);
            false
        });
        self.rebuild(false);
    }

    fn listings(&mut self, session: Session, list: Vec<Listing>) {
        let keep = list.iter().map(|room| room.local).collect();
        let live = self.live.as_mut().unwrap();
        let mut joined = None;
        let account = &mut self
            .accounts
            .store
            .streams
            .get_mut(&session)
            .unwrap()
            .account;
        for entry in list {
            let target = Conversation {
                session,
                local: entry.local,
            };
            let row = *self.accounts.rows.entry(target).or_insert_with(|| {
                live.next_row += 1;
                live.next_row
            });
            let room = account.rooms.entry(entry.local).or_insert_with(|| Room {
                name: String::new(),
                access: entry.access,
                unread: 0,
                messages: BTreeMap::new(),
                order: vec![],
                page_generation: 0,
            });
            room.name.clone_from(&entry.name);
            if room.access == Access::Invited
                && entry.access != Access::Invited
                && self.flow.active == Some(target)
            {
                joined = Some(target);
            }
            room.access = entry.access;
            room.unread = entry.unread;
            live.ranks.insert(row, entry.rank);
            live.avatars.set_source(target, entry.avatar);
            let mut meta = entry.meta;
            let tag = entry
                .folders
                .iter()
                .take(2)
                .map(|s| s.to_uppercase())
                .collect::<Vec<_>>()
                .join("   ");
            meta.groups = entry.folders;
            self.finder.metadata.insert(target, meta);
            let origin = identity(session.account);
            let chat = model::Chat {
                target,
                key: row,
                initials: initials(&entry.name),
                tag,
                name: entry.name,
                offline: account.connection != Some(Connection::Online),
                account: origin,
                color: [
                    "#457fc1", "#9e629e", "#468a84", "#a97049", "#6a70bd", "#ba596d",
                ][(entry.local % 6) as usize],
                time: chrono::DateTime::from_timestamp_millis(entry.rank)
                    .filter(|_| entry.rank > 0)
                    .map(|t| t.format("%H:%M").to_string())
                    .unwrap_or_default(),
                draft: self
                    .flow
                    .rooms
                    .get(&target)
                    .map(|s| s.draft.clone())
                    .unwrap_or_default(),
                preview: if entry.access == Access::Invited {
                    "Invitation to join".into()
                } else if entry.preview.is_empty() {
                    room.preview().into()
                } else {
                    entry.preview
                },
                unread: entry.unread,
            };
            if self.chats.get(&row) != Some(&chat) {
                self.dirty = true;
                self.chats.insert(row, chat);
            }
        }
        if let Some(target) = joined {
            live.command(session, Request::Open(target.local));
        }
        self.remove_live(session, &keep);
    }

    pub fn flush_live(&mut self) {
        let live = self.live.as_mut().unwrap();
        let mut changed = false;
        for (&id, state) in &mut self.flow.rooms {
            let Some(room) = self.accounts.store.room(id) else {
                continue;
            };
            if self.chats[&self.accounts.rows[&id]].offline {
                continue;
            }
            for send in &mut state.sends {
                if send.status != Delivery::Local {
                    continue;
                }
                changed = true;
                send.status = if room.access == Access::Member
                    && send
                        .parent
                        .is_none_or(|key| room.messages.contains_key(&key))
                    && live.command(
                        id.session,
                        Request::Send {
                            room: id.local,
                            key: send.key,
                            parent: send.parent,
                            text: send.text.clone(),
                        },
                    ) {
                    Delivery::Pending
                } else {
                    Delivery::Failed
                };
            }
        }
        if changed {
            self.refresh_thread();
        }
    }

    pub fn live_action(&mut self) -> bool {
        let Some(live) = &mut self.live else {
            return false;
        };
        let Some(id) = self.flow.active else {
            return false;
        };
        if self.flow.search.is_some() {
            return false;
        }
        if self.accounts.store.room(id).unwrap().access == Access::Invited {
            live.command(id.session, Request::Join(id.local));
            return true;
        }
        if let Some((target, _, _)) = &live.editing
            && *target == id
        {
            let (_, _, draft) = live.editing.take().unwrap();
            self.flow.rooms.get_mut(&id).unwrap().draft = draft.clone();
            self.timeline.field.set_text(&mut self.ui, &draft);
            self.sync_card(id);
            return true;
        }
        if self.flow.rooms[&id]
            .sends
            .iter()
            .any(|s| s.status == Delivery::Review)
        {
            live.command(id.session, Request::Open(id.local));
            return true;
        }
        false
    }
}
