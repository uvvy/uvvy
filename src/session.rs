//! Offline session driver. Only the fixture profile stores synthetic history.
use super::*;
#[cfg(any(test, feature = "fake"))]
use serde::{Deserialize, Serialize};
#[cfg(any(test, feature = "fake"))]
use workflow::{CachedRoom, Reading};

impl Inbox {
    #[cfg(any(test, feature = "fake"))]
    pub fn destination(&self) -> Option<u64> {
        if self.flow.focus != Focus::Inbox {
            self.flow
                .active
                .and_then(|id| self.accounts.rows.get(&id).copied())
        } else {
            self.list.selected()
        }
    }

    pub fn open(&mut self, row: u64) {
        self.finder.jump = None;
        self.remember();
        self.pressed = None;
        self.selecting = false;
        self.flow.search = None;
        let target = self.chats[&row].target;
        if let Some(fwd) = self.forward.as_mut() {
            if fwd.from.session != target.session {
                return;
            }
            fwd.to = Some(target);
        }
        self.menu.remember(target);
        if self.flow.active != Some(target) {
            self.timeline.reset(&mut self.ui);
        }
        self.flow.active = Some(target);
        self.flow.focus = Focus::History;
        self.resize(self.size);
        #[cfg(any(test, feature = "fake"))]
        let connected = self.connected_mode();
        if let Some(live) = &mut self.live {
            live.command(target.session, live::Request::Open(target.local));
        }
        let room = self.accounts.store.room_mut(target).unwrap();
        #[cfg(any(test, feature = "fake"))]
        if !connected && room.access != domain::Access::Invited && !room.messages.contains_key(&75)
        {
            for message in fixtures::history(75, 100) {
                room.merge(message);
            }
        }
        let state = self.flow.rooms.entry(target).or_default();
        if state.position.is_none() && room.unread > 0 {
            state.unread = room
                .ordered()
                .map(|message| &message.id)
                .rev()
                .nth(room.unread as usize - 1)
                .copied();
        }
        let pos = state.position;
        let first = state.unread;
        self.timeline.field.set_text(&mut self.ui, &state.draft);
        let source = self.chats[&row].source();
        self.timeline.field.set_name(tr!("Message from {source}"));
        self.refresh_thread();
        if let Some(pos) = pos {
            pos.restore(&mut self.timeline.list);
        } else if let Some(key) = first {
            self.timeline.select_message(key);
            if let Some(y) = self
                .timeline
                .list
                .selected()
                .and_then(|row| self.timeline.list.row_top(row))
            {
                self.timeline.list.apply(ListAction::Scroll(y));
            }
        } else {
            self.timeline.list.apply(ListAction::Last);
        }
        self.focus(Focus::History);
    }

    pub fn close_thread(&mut self) {
        self.gallery.close();
        self.remember();
        self.pressed = None;
        self.selecting = false;
        self.flow.search = None;
        self.finder.jump = None;
        self.flow.active = None;
        self.timeline.field.set_text(&mut self.ui, "");
        self.timeline.reset(&mut self.ui);
        self.focus(Focus::Inbox);
        self.resize(self.size);
    }

    pub fn load_older(&mut self) {
        let Some(id) = self.flow.active else { return };
        if let Some(live) = &mut self.live {
            if live.more.get(&id) == Some(&true)
                && live.command(id.session, live::Request::Older(id.local))
            {
                live.more.insert(id, false);
            }
        } else {
            #[cfg(any(test, feature = "fake"))]
            self.fixture_page(id);
        }
    }
    #[cfg(any(test, feature = "fake"))]
    fn fixture_page(&mut self, id: Conversation) {
        let room = self.accounts.store.room(id).unwrap();
        if room.access == domain::Access::Invited || room.page_generation != 0 {
            return;
        }
        let generation = room.page_generation + 1;
        let source = self.accounts.sources.get_mut(&id.session).unwrap();
        let start = source.emit(id.local, domain::Change::RequestPage(generation));
        let page = source.emit(
            id.local,
            domain::Change::Page {
                generation,
                messages: fixtures::history(1, 75),
            },
        );
        self.receive(start);
        self.enqueue(page);
    }

    pub fn latest(&mut self) {
        let Some(id) = self.flow.active else { return };
        self.timeline.list.apply(ListAction::Last);
        let state = self.flow.rooms.get_mut(&id).unwrap();
        state.newer = 0;
        state.unread = None;
        if let Some(live) = &mut self.live {
            live.command(id.session, live::Request::Read(id.local));
        }
        self.accounts.store.room_mut(id).unwrap().unread = 0;
        self.sync_card(id);
        self.refresh_thread();
    }

    pub fn sync_card(&mut self, id: Conversation) {
        let row = self.accounts.rows[&id];
        let chat = self.chats.get_mut(&row).unwrap();
        let draft = &self.flow.rooms[&id].draft;
        let resized = chat.draft.is_empty() != draft.is_empty();
        let unread = chat.unread;
        chat.draft.clone_from(draft);
        chat.refresh(&self.accounts.store);
        self.dirty = true;
        if resized || unread != chat.unread || !self.query.is_empty() {
            self.rebuild(false);
        }
    }

    pub fn submit(&mut self) {
        let Some(id) = self.flow.active else { return };
        if self.flow.search.is_some() {
            self.find_next(false);
            return;
        }
        if self.accounts.store.room(id).unwrap().access != domain::Access::Member {
            return;
        }
        if self.save_live_edit(id) {
            return;
        }
        if self.flow.rooms.get_mut(&id).unwrap().queue().is_none() {
            return;
        }
        self.timeline.field.set_text(&mut self.ui, "");
        self.sync_card(id);
        self.refresh_thread();
        self.latest();
        self.focus(Focus::Composer);
    }

    pub fn action(&mut self) {
        if self.live_action() {
            return;
        }
        let Some(id) = self.flow.active else { return };
        if self.flow.search.is_some() {
            self.find_next(true);
            return;
        }
        if self.accounts.store.room(id).unwrap().access != domain::Access::Member {
            return;
        }
        let state = self.flow.rooms.get_mut(&id).unwrap();
        if state.reply.take().is_none() {
            if let Some(send) = state
                .sends
                .iter_mut()
                .find(|s| matches!(s.status, Delivery::Failed | Delivery::Review))
            {
                if send.status == Delivery::Review {
                    // Ask the fixture for its accepted receipt. Never blindly retry.
                    if send.receipt.is_some_and(|key| {
                        self.accounts
                            .store
                            .room(id)
                            .unwrap()
                            .messages
                            .contains_key(&key)
                    }) {
                        send.status = Delivery::Confirmed;
                    }
                } else {
                    send.status = Delivery::Local;
                }
                self.refresh_thread();
            } else {
                state.reply = self
                    .timeline
                    .selected_message()
                    .and_then(|key| state.native(key));
            }
        }
        self.focus(Focus::Composer);
    }

    // One scheduled step per active conversation. Recording the receipt and
    // projecting the acknowledgment are distinct steps for disconnect tests.
    #[cfg(any(test, feature = "fake"))]
    pub fn advance(&mut self) {
        let mut packets = Vec::new();
        for (&id, state) in &mut self.flow.rooms {
            let online = !self.chats[&self.accounts.rows[&id]].offline;
            for send in &mut state.sends {
                match send.status {
                    Delivery::Local if online => {
                        if std::mem::take(&mut state.fail_next) {
                            send.status = Delivery::Failed;
                            continue;
                        }
                        let command = domain::Reply {
                            target: id,
                            text: send.text.clone(),
                            parent: send.parent,
                        };
                        let source = self.accounts.sources.get_mut(&id.session).unwrap();
                        match self.accounts.store.dispatch(source.as_mut(), command) {
                            Ok(packet) => {
                                let domain::Change::Posted(message) = &packet.change else {
                                    unreachable!()
                                };
                                send.receipt = Some(message.id);
                                send.status = if std::mem::take(&mut state.lose_receipt) {
                                    Delivery::Review
                                } else {
                                    Delivery::Pending
                                };
                                packets.push(packet);
                            }
                            Err(domain::Refusal::Offline) => {}
                            Err(_) => send.status = Delivery::Failed,
                        }
                    }
                    Delivery::Pending if !online => send.status = Delivery::Uncertain,
                    Delivery::Pending | Delivery::Uncertain if online => {
                        send.status = if send.receipt.is_some_and(|key| {
                            self.accounts
                                .store
                                .room(id)
                                .unwrap()
                                .messages
                                .contains_key(&key)
                        }) {
                            Delivery::Confirmed
                        } else {
                            Delivery::Review
                        };
                    }
                    _ => {}
                }
            }
        }
        for packet in packets {
            self.receive(packet);
        }
        self.refresh_thread();
    }

    pub fn schedule(&mut self, _host: &mut HostContext<'_>) {
        if self.live.is_some() {
            self.flush_live();
        } else {
            #[cfg(any(test, feature = "fake"))]
            self.schedule_fixture(_host);
        }
    }
    #[cfg(any(test, feature = "fake"))]
    fn schedule_fixture(&mut self, host: &mut HostContext<'_>) {
        if self.next_tick.is_some_and(|time| time <= host.now) {
            self.next_tick = None;
            self.advance();
        }
        let pending = self.flow.rooms.iter().any(|(id, state)| {
            state.sends.iter().any(|send| {
                send.status == Delivery::Pending
                    || (matches!(send.status, Delivery::Local | Delivery::Uncertain)
                        && !self.chats[&self.accounts.rows[id]].offline)
            })
        });
        if pending {
            let at = *self
                .next_tick
                .get_or_insert(host.now + Duration::from_millis(450));
            host.request_frame_at(at);
        }
    }
}

#[cfg(any(test, feature = "fake"))]
#[derive(Serialize, Deserialize)]
struct Profile {
    version: u32,
    active: Option<String>,
    focus: Focus,
    rooms: BTreeMap<String, CachedRoom>,
    folder: usize,
    folders: [Position; 3],
    offline: BTreeSet<String>,
}

#[cfg(any(test, feature = "fake"))]
fn address(id: Conversation) -> String {
    let session = id.session;
    format!(
        "{}/{}/{}/{}",
        session.account.adapter, session.account.local, session.generation, id.local
    )
}

#[cfg(any(test, feature = "fake"))]
impl Inbox {
    #[cfg(feature = "fake")]
    pub fn restore_profile(&mut self) -> Result<(), String> {
        self.state_path = std::env::var_os("UVVY_FIXTURE_STATE").map(Into::into);
        self.resize(DESKTOP);
        let fresh = self.state_path.as_ref().is_none_or(|p| !p.exists());
        self.read_profile()?;
        if fresh {
            self.open(1);
            self.focus(Focus::Inbox);
        }
        Ok(())
    }

    pub fn read_profile(&mut self) -> Result<(), String> {
        let Some(path) = &self.state_path else {
            return Ok(());
        };
        let data = match std::fs::read(path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        let mut profile: Profile = serde_json::from_slice(&data).map_err(|e| e.to_string())?;
        if profile.version != 1 || profile.folder > 2 {
            return Err("Unsupported fixture profile".into());
        }
        let mut active = None;
        for (&session, source) in &mut self.accounts.sources {
            if profile
                .offline
                .contains(&address(Conversation { session, local: 0 }))
            {
                self.accounts
                    .store
                    .receive(source.status(Connection::Offline));
            }
        }
        for (&row, chat) in &mut self.chats {
            let id = chat.target;
            let name = address(id);
            if let Some(mut cached) = profile.rooms.remove(&name) {
                let room = self.accounts.store.room_mut(id).unwrap();
                if cached.messages.iter().any(|m| m.id == 1) {
                    room.page_generation = 1;
                }
                for m in cached.messages {
                    room.merge(m);
                }
                room.unread = cached.unread;
                self.accounts
                    .sources
                    .get_mut(&id.session)
                    .unwrap()
                    .resume(*room.messages.last_key_value().unwrap().0);
                for send in &mut cached.state.sends {
                    if send.status == Delivery::Pending {
                        send.status = Delivery::Uncertain;
                    }
                }
                chat.draft.clone_from(&cached.state.draft);
                self.flow.rooms.insert(id, cached.state);
            }
            chat.refresh(&self.accounts.store);
            if profile.active.as_ref() == Some(&name) {
                active = Some(row);
            }
        }
        self.flow.folder = profile.folder;
        self.flow.folders = profile.folders;
        self.rebuild(false);
        self.flow.folders[self.flow.folder].restore(&mut self.list);
        if let Some(row) = active {
            self.open(row);
            self.focus(profile.focus);
        }
        Ok(())
    }

    pub fn save_profile(&mut self) -> Result<(), String> {
        if self.connected_mode() {
            return Ok(());
        }
        let Some(path) = self.state_path.clone() else {
            return Ok(());
        };
        self.remember();
        self.flow.folders[self.flow.folder] = Position::capture(&self.list);
        let rooms = self
            .chats
            .values()
            .filter_map(|chat| {
                let id = chat.target;
                let room = self.accounts.store.room(id)?;
                if !self.flow.rooms.contains_key(&id) && room.messages.len() == 1 {
                    return None;
                }
                Some((
                    address(id),
                    CachedRoom {
                        state: self
                            .flow
                            .rooms
                            .get(&id)
                            .cloned()
                            .unwrap_or_else(Reading::default),
                        messages: room.messages.values().cloned().collect(),
                        unread: room.unread,
                    },
                ))
            })
            .collect();
        let offline = self
            .accounts
            .store
            .streams
            .iter()
            .filter(|(_, s)| s.account.connection == Some(Connection::Offline))
            .map(|(&session, _)| address(Conversation { session, local: 0 }))
            .collect();
        let profile = Profile {
            version: 1,
            rooms,
            active: self.flow.active.map(address),
            offline,
            focus: self
                .flow
                .search
                .as_ref()
                .map_or(self.flow.focus, |s| s.focus),
            folder: self.flow.folder,
            folders: self.flow.folders,
        };
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let tmp = path.with_added_extension(format!("{}.tmp", std::process::id()));
        let mut file = options.open(&tmp).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut file, &profile).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(tmp, path).map_err(|e| e.to_string())
    }
}
