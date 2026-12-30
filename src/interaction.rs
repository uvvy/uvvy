use super::*;
use syna::{a11y, edit::Edit};
use workflow::Search;

impl Inbox {
    pub(crate) fn writable(&self) -> bool {
        self.flow
            .active
            .and_then(|id| self.accounts.store.room(id))
            .is_some_and(|room| room.access == domain::Access::Member)
    }

    pub fn focus(&mut self, focus: Focus) {
        let focus = if focus == Focus::Composer && !self.writable() {
            Focus::History
        } else {
            focus
        };
        self.flow.focus = focus;
        self.list.apply(ListAction::Focus(focus == Focus::Inbox));
        self.timeline
            .list
            .apply(ListAction::Focus(focus == Focus::History));
        self.sync_focus();
    }

    pub fn sync_focus(&mut self) -> bool {
        if let Some(p) = self.finder.panel.as_ref() {
            return !p.field.focused(&self.ui) && p.field.focus(&mut self.ui);
        }
        let entity = match self.flow.focus {
            Focus::Inbox => self.list.root.0,
            Focus::History => self.timeline.list.root.0,
            Focus::Search | Focus::Composer => self.timeline.field.root(),
        };
        if self.ui.input().focus() == Some(entity) {
            return false;
        }
        self.ui
            .change_focus(|input, world| input.focus_entity(world, entity))
    }

    pub fn folder(&mut self, index: usize) {
        if self.flow.search.is_some() {
            self.done();
        }
        if !self.query.is_empty() {
            self.query.clear();
            self.filter();
        }
        if self.shortcuts.active.take().is_none() {
            self.flow.folders[self.flow.folder] = Position::capture(&self.list);
        }
        self.flow.folder = index;
        self.rebuild(false);
        self.list.apply(ListAction::First);
        self.flow.folders[index].restore(&mut self.list);
        if !self.left_visible() {
            self.close_thread();
        }
        self.focus(Focus::Inbox);
    }

    pub fn find(&mut self) {
        if self.flow.active.is_none() {
            return;
        }
        if self.flow.search.is_some() {
            self.done();
            return;
        }
        self.flow.search = Some(Search {
            origin: Position::capture(&self.timeline.list),
            focus: self.flow.focus,
            ..Default::default()
        });
        if !self.connected_mode() {
            self.load_older();
        }
        self.timeline.field.set_text(&mut self.ui, "");
        self.timeline.field.set_name(tr!("Find in conversation"));
        self.focus(Focus::Search);
    }

    pub fn done(&mut self) {
        let Some(search) = self.flow.search.take() else {
            return;
        };
        let id = self.flow.active.unwrap();
        self.timeline
            .field
            .set_text(&mut self.ui, &self.flow.rooms[&id].draft);
        let source = self.chats[&self.accounts.rows[&id]].source();
        self.timeline.field.set_name(tr!("Message from {source}"));
        search.origin.restore(&mut self.timeline.list);
        self.focus(search.focus);
    }

    pub fn find_next(&mut self, back: bool) {
        if let Some(key) = self.flow.search.as_mut().and_then(|s| s.step(back)) {
            self.timeline.select_message(key);
        }
    }

    pub fn edited(&mut self) {
        let Some(id) = self.flow.active else { return };
        let text = self.timeline.field.editor().text();
        if let Some(search) = &mut self.flow.search {
            if search.query == text {
                return;
            }
            search.query = text.to_owned();
            search.update(
                &self.flow.rooms[&id].project(self.accounts.store.room(id).unwrap()),
                self.accounts.store.room(id).unwrap(),
                &self.chats[&self.accounts.rows[&id]],
                &self.flow.rooms[&id],
                &self.finder,
            );
            if let Some(&key) = search.hits.first() {
                self.timeline.select_message(key);
            } else {
                search.origin.restore(&mut self.timeline.list);
            }
        } else {
            let state = self.flow.rooms.get_mut(&id).unwrap();
            if state.draft != text {
                state.draft = text.into();
                self.sync_card(id);
            }
        }
    }

    fn controls(&self) -> Vec<(Entity, &'static str, &'static str)> {
        let mut controls = vec![];
        if self.left_visible() {
            for (key, label) in [
                (
                    "inbox",
                    if self.connected_mode() {
                        "Manage accounts"
                    } else {
                        "Open collections"
                    },
                ),
                ("all", "All chats"),
                ("unread", "Unread chats"),
                ("drafts", "Drafts"),
                ("folders", "Folders"),
                ("saved", "Saved filters"),
            ] {
                if let Some(id) = self.rail.entity(&[key]) {
                    controls.push((id, key, label));
                }
            }
            for (id, _) in self.shortcuts.buttons(&self.rail) {
                controls.push((id, "native", "Chat folder"));
            }
            for (key, label) in [
                ("filter", "Filter chats"),
                ("discover", "Search all collections"),
            ] {
                if let Some((id, _)) = self.header.control(&self.ui, key) {
                    controls.push((id, key, label));
                }
            }
        }
        let mut add = |screen: &Screen<()>, key: &'static str, label: &'static str| {
            if let Some((id, _)) = screen.control(&self.ui, key) {
                controls.push((id, key, label));
            }
        };
        if self.flow.active.is_some() {
            let search = self.flow.search.is_some();
            add(&self.timeline.top, "back", "Back to chats");
            add(&self.timeline.top, "info", "Load earlier messages");
            add(
                &self.timeline.top,
                "search",
                if search {
                    "End search"
                } else {
                    "Find in conversation"
                },
            );
            add(
                &self.timeline.top,
                "jump",
                if search {
                    "Next result"
                } else if self.forward.is_some() {
                    "Confirm forward here"
                } else {
                    "Jump to latest"
                },
            );
            if self.writable() || search || self.connected_mode() {
                add(&self.timeline.bar, "action", "Reply");
                add(&self.timeline.bar, "emoji", "Choose emoji");
                add(
                    &self.timeline.bar,
                    "send",
                    if search { "Next result" } else { "Send" },
                );
            }
        }
        controls
    }

    fn click(&mut self, id: Entity, key: &str) {
        match key {
            "native" => {
                let Some(folder) = self
                    .shortcuts
                    .buttons(&self.rail)
                    .find_map(|(entity, key)| (entity == id).then(|| key.clone()))
                else {
                    return;
                };
                self.folder(0);
                self.shortcuts.active = Some(folder);
                self.rebuild(false);
                self.list.apply(ListAction::First);
            }
            "inbox" => {
                if let Some(live) = &mut self.live {
                    live.open = true;
                    return;
                }
                self.show_search(search::Scope::All);
            }
            "folders" => self.show_search(search::Scope::Folders),
            "saved" => self.show_search(search::Scope::Saved),
            "discover" => self.show_search(search::Scope::All),
            "all" => self.folder(0),
            "unread" => self.folder(1),
            "drafts" => self.folder(2),
            "filter" => {
                self.done();
                self.focus(Focus::Inbox);
            }
            "back" => self.close_thread(),
            "info" => self.load_older(),
            "search" => self.find(),
            "jump" if self.flow.search.is_some() => self.find_next(false),
            "jump" if self.forward.is_some() => self.forward_action(),
            "jump" => self.latest(),
            "emoji" => self.show_search(search::Scope::Emoji),
            "send" => self.submit(),
            "action" => self.action(),
            _ => {}
        }
    }

    fn hit(&self, p: [f32; 2]) -> Option<(Entity, &'static str)> {
        self.controls()
            .into_iter()
            .find(|(e, _, _)| {
                self.ui.accessible_bounds(*e).is_some_and(|r| {
                    p[0] >= r.x
                        && p[0] < r.x + r.size.width
                        && p[1] >= r.y - 4.
                        && p[1] < r.y + r.size.height + 4.
                })
            })
            .map(|(e, k, _)| (e, k))
    }

    fn pointer(&mut self, p: [f32; 2], down: bool, host: &mut HostContext<'_>) {
        if down {
            self.inline_press = None;
        }
        if p[1] >= timeline::TOP
            && p[1] < self.size.height - timeline::BAR
            && let Some((id, action, _)) = self
                .inline_buttons()
                .into_iter()
                .find(|(id, _, _)| message_menu::contains(&self.ui, *id, p))
        {
            if down {
                self.selecting = false;
                self.pressed = None;
                self.inline_press = Some((id, action));
            } else if self.inline_press.take() == Some((id, action.clone())) {
                self.activate_inline(action);
            }
            self.timeline.end_drag();
            return;
        }
        if !down && self.inline_press.take().is_some() {
            return;
        }
        let hit = self.hit(p);
        self.timeline.copied_link = false;
        if down {
            self.selecting = false;
            self.pressed = hit.map(|(e, _)| e);
        }
        if !down && (hit.is_some() || (self.left_visible() && p[0] < self.left_width())) {
            self.timeline.end_drag();
        }
        if let Some((id, key)) = hit {
            if !down && self.pressed.take() == Some(id) {
                self.click(id, key);
            }
            return;
        }
        if !down && self.pressed.take().is_some() {
            return;
        }
        if self.left_visible() && p[0] < self.left_width() {
            if p[0] < RAIL {
                return;
            }
            if down {
                self.done();
                self.focus(Focus::Inbox);
            }
            if let Some(row) = self.list.pointer([p[0] - RAIL, p[1] - HEADER], down) {
                self.open(row);
            }
        } else if self.flow.active.is_some() {
            if down
                && (self.writable() || self.flow.search.is_some())
                && self
                    .timeline
                    .field
                    .point(&mut self.ui, p, false, host.clipboard)
            {
                self.selecting = true;
                self.focus(if self.flow.search.is_some() {
                    Focus::Search
                } else {
                    Focus::Composer
                });
                return;
            }
            let x = if self.split() {
                self.left_width() + 1.
            } else {
                0.
            };
            let point = [p[0] - x, p[1] - timeline::TOP];
            let action = self.timeline.select_text(point, down, !down);
            if self.timeline.list.pointer(point, down).is_some() && self.flow.search.is_none() {
                self.focus(Focus::History);
                if let Some(rich::Action::Link(url)) = action {
                    self.timeline.copied_link = host.clipboard.write(&url);
                } else if let Some(action) = action {
                    self.card_action(action);
                }
            }
        }
    }

    fn history(&mut self, action: ListAction) {
        let previous = self.timeline.list.selected();
        self.timeline.list.apply(action);
        if previous != self.timeline.list.selected() {
            self.timeline.member = None;
        }
        if self.timeline.list.offset() == 0. {
            self.load_older();
        }
        if self.timeline.end()
            && self.flow.search.is_none()
            && matches!(action, ListAction::Scroll(_) | ListAction::Last)
        {
            self.latest();
        }
    }

    fn keyboard(
        &mut self,
        key: Key,
        text: Option<String>,
        mods: Modifiers,
        repeat: bool,
        host: &mut HostContext<'_>,
    ) {
        use NamedKey::*;
        let shortcut = mods.control || mods.meta;
        if self.flow.focus == Focus::History
            && !repeat
            && mods.alt
            && let Key::Character(letter) = &key
            && let Ok(i) = letter.parse::<usize>()
            && i > 0
        {
            self.card_action(rich::Action::Vote(i - 1));
            return;
        }
        if let Key::Character(letter) = &key
            && shortcut
        {
            match letter.to_lowercase().as_str() {
                "f" if mods.shift && self.flow.focus == Focus::History => {
                    if !repeat {
                        self.forward_action();
                    }
                    return;
                }
                "s" if mods.shift && self.flow.focus == Focus::History => {
                    if !repeat {
                        self.card_action(rich::Action::Reveal);
                    }
                    return;
                }
                "o" if self.flow.focus == Focus::History => {
                    self.card_action(rich::Action::Photo);
                    return;
                }
                "c" if self.flow.focus == Focus::History => {
                    self.timeline.copy_message(host.clipboard);
                    return;
                }
                "r" if self.flow.focus == Focus::History && mods.shift => {
                    if !repeat {
                        self.card_action(rich::Action::React("👍".into()));
                    }
                    return;
                }
                "k" | "f" if letter.eq_ignore_ascii_case("k") || self.flow.active.is_none() => {
                    self.show_search(search::Scope::All);
                    return;
                }
                "l" if self.flow.search.is_some() => {
                    self.timeline.field.set_text(&mut self.ui, "");
                    self.edited();
                    return;
                }
                "f" if self.flow.active.is_some() => {
                    self.find();
                    return;
                }
                "r" if self.flow.active.is_some() => {
                    self.action();
                    return;
                }
                "1" | "2" | "3" => {
                    self.folder(letter.parse::<usize>().unwrap() - 1);
                    return;
                }
                _ => {}
            }
        }
        if let Key::Named(named) = key
            && !repeat
            && mods == Modifiers::default()
        {
            match named {
                #[cfg(any(test, feature = "fake"))]
                F2 | F3 | F4 => {
                    self.simulate(named);
                    return;
                }
                #[cfg(any(test, feature = "fake"))]
                F7 | F8 => {
                    if let Some(id) = self.flow.active {
                        let state = self.flow.rooms.get_mut(&id).unwrap();
                        state.fail_next = named == F7;
                        state.lose_receipt = named == F8;
                    }
                    return;
                }
                Escape if self.forward.is_some() => {
                    self.cancel_forward();
                    return;
                }
                Escape if self.flow.search.is_some() => {
                    self.done();
                    return;
                }
                Escape if self.flow.focus == Focus::Composer => {
                    self.focus(Focus::History);
                    return;
                }
                Escape
                    if self.flow.active.is_some()
                        && (self.flow.focus != Focus::Inbox || self.query.is_empty()) =>
                {
                    self.close_thread();
                    return;
                }
                Tab if self.flow.active.is_some() && self.flow.search.is_none() => {
                    let next = match self.flow.focus {
                        Focus::Inbox => Focus::History,
                        Focus::History => Focus::Composer,
                        _ if self.split() => Focus::Inbox,
                        _ => Focus::History,
                    };
                    self.focus(next);
                    return;
                }
                Enter => {
                    match self.flow.focus {
                        Focus::Inbox => {
                            if let Some(row) = self.list.selected() {
                                self.open(row);
                            }
                        }
                        Focus::History => self.action(),
                        _ => self.submit(),
                    }
                    return;
                }
                _ => {}
            }
        }
        if self.flow.search.is_some() && key == Key::Named(Enter) && mods.shift && !repeat {
            self.find_next(true);
            return;
        }
        if repeat && key == Key::Named(Enter) {
            return;
        }
        if self.flow.focus == Focus::Inbox {
            if !shortcut && !mods.alt {
                self.key(key, text);
            }
            return;
        }
        if self.flow.focus == Focus::History {
            let action = match key {
                Key::Named(ArrowUp) => ListAction::Previous,
                Key::Named(ArrowDown) => ListAction::Next,
                Key::Named(Home) => {
                    self.load_older();
                    ListAction::First
                }
                Key::Named(End) => ListAction::Last,
                Key::Named(PageUp) => ListAction::PageUp,
                Key::Named(PageDown) => ListAction::PageDown,
                Key::Character(_) | Key::Named(Space) => {
                    self.focus(Focus::Composer);
                    ListAction::Focus(false)
                }
                _ => return,
            };
            if self.flow.focus == Focus::History {
                self.history(action);
                return;
            }
        }
        if self.flow.focus != Focus::Search && !self.writable() {
            return;
        }
        if let Some(op) = host::editor_key(&key, text.as_deref(), mods, Edit::Newline) {
            self.timeline
                .field
                .command(&mut self.ui, op, host.clipboard);
            self.edited();
        }
    }

    pub fn interact(&mut self, event: Event, host: &mut HostContext<'_>) {
        if self.menu_input(&event, host) || self.gallery_input(&event) {
            host.request_redraw();
            return;
        }
        if (!self.finder.open()
            || self.live.as_ref().is_some_and(|l| l.open)
            || matches!(event, Event::Closing | Event::CloseRequested))
            && self.live_event(&event, host)
        {
            host.request_redraw();
            return;
        }
        if self.finder.open()
            && !matches!(
                event,
                Event::Viewport(_)
                    | Event::Focus(_)
                    | Event::Presented(_)
                    | Event::Occluded(_)
                    | Event::Closing
                    | Event::CloseRequested
            )
        {
            self.search_input(event, host);
            return;
        }
        match event {
            Event::Key {
                key: Key::Named(key),
                modifiers,
                pressed: true,
                repeat: false,
                ..
            } if self.flow.focus == Focus::History
                && (key == NamedKey::ContextMenu || (key == NamedKey::F10 && modifiers.shift)) =>
            {
                self.context_selected()
            }
            Event::Viewport(v) => {
                self.resize(v.size);
                if !self.left_visible() && self.flow.focus == Focus::Inbox {
                    self.focus(Focus::History);
                }
            }
            Event::Key {
                key,
                text,
                pressed: true,
                modifiers,
                repeat,
            } => self.keyboard(key, text, modifiers, repeat, host),
            Event::Commit(text) if self.flow.focus == Focus::Inbox => {
                self.query.push_str(&text);
                self.filter();
            }
            Event::Commit(text) if self.writable() || self.flow.search.is_some() => {
                if self.flow.focus == Focus::History {
                    self.focus(Focus::Composer);
                }
                self.timeline.field.commit_ime(&mut self.ui, &text);
                self.edited();
            }
            Event::Preedit(text, range) => self.timeline.field.preedit(&mut self.ui, &text, range),
            Event::CancelIme => self.timeline.field.preedit(&mut self.ui, "", None),
            Event::Pointer {
                position, change, ..
            } => {
                self.cursor = position;
                match change {
                    PointerChange::Down(PointerButton::Secondary) => self.context_at(position),
                    PointerChange::Down(PointerButton::Primary) => {
                        self.pointer(position, true, host)
                    }
                    PointerChange::Up(PointerButton::Primary) => {
                        if !std::mem::take(&mut self.selecting) {
                            self.pointer(position, false, host);
                        }
                    }
                    PointerChange::Move if self.selecting => {
                        self.timeline
                            .field
                            .point(&mut self.ui, position, true, host.clipboard);
                    }
                    PointerChange::Move if self.timeline.selection.is_some() => {
                        let x = if self.split() {
                            self.left_width() + 1.
                        } else {
                            0.
                        };
                        self.timeline.select_text(
                            [position[0] - x, position[1] - timeline::TOP],
                            false,
                            false,
                        );
                    }
                    PointerChange::Cancel => {
                        self.inline_press = None;
                        self.timeline.selection = None;
                        self.timeline.dirty = true;
                        self.selecting = false;
                        self.pressed = None;
                    }
                    _ => return,
                }
            }
            Event::Scroll(delta) => {
                let amount = match delta {
                    Scroll::Lines([_, y]) => y * 56.,
                    Scroll::Pixels([_, y]) => y,
                };
                let action = ListAction::Scroll(-f64::from(amount));
                if self.left_visible() && self.cursor[0] < self.left_width() {
                    self.list.apply(action);
                } else if self.flow.active.is_none() {
                    return;
                } else if self.cursor[1] > self.size.height - timeline::BAR {
                    self.timeline.field.scroll(-amount);
                } else {
                    self.history(action);
                }
            }
            Event::Access(request) => self.access(request, host),
            Event::CloseRequested =>
            {
                #[cfg(any(test, feature = "fake"))]
                if let Err(error) = self.save_profile() {
                    eprintln!("Could not save fixture state: {error}");
                }
            }
            Event::Focus(active) => {
                self.inline_press = None;
                self.selecting = false;
                self.pressed = None;
                self.list
                    .apply(ListAction::Focus(active && self.flow.focus == Focus::Inbox));
                self.timeline.list.apply(ListAction::Focus(
                    active && self.flow.focus == Focus::History,
                ));
            }
            _ => return,
        }
        host.request_redraw();
    }

    pub fn provide(&self, window: &mut a11y::Window) {
        if let Some(live) = &self.live
            && live.open
        {
            live.provide(&self.ui, window);
            return;
        }
        if self.gallery.current.is_some() {
            self.gallery.provide(&self.ui, window);
            return;
        }
        if self.menu.provide(&self.ui, window) {
            return;
        }
        if self.finder.open() {
            self.finder.provide(&self.ui, window);
            return;
        }
        let mut trees = vec![];
        if self.left_visible() {
            let state = self.list.semantics(|key| {
                let c = &self.chats[&key];
                format!(
                    "{}, {}, {}, {} unread",
                    c.name,
                    c.source(),
                    c.preview,
                    c.unread
                )
            });
            trees.push(
                self.list
                    .accessibility(&self.ui, state, "Inbox", "Chat", "chats", None),
            );
        }
        if let Some(id) = self.flow.active {
            let timeline = &self.timeline;
            let source = self.chats[&self.accounts.rows[&id]].source();
            let state = timeline.list.semantics(|key| {
                let c = timeline.items.iter().find(|c| c.key == key).unwrap();
                format!(
                    "{}, {}, {}, {}",
                    c.author,
                    c.detail,
                    c.reply
                        .as_ref()
                        .map(|q| format!("Reply to {}, {}", q.author, q.excerpt))
                        .unwrap_or_default(),
                    c.copy_text()
                )
            });
            trees.push(
                timeline
                    .list
                    .accessibility(&self.ui, state, &source, "Message", "messages", None),
            );
            for (entity, _, description) in self
                .inline_buttons()
                .into_iter()
                .map(|(e, _, label)| (e, 0, label))
                .chain(timeline.media_buttons())
            {
                trees.push(self.ui.accessible_button(entity, description, None));
            }
            if (self.writable() || self.flow.search.is_some())
                && let Some(field) = timeline.field.accessibility(&self.ui)
            {
                trees.push(field);
            }
        }
        for (entity, key, label) in self.controls() {
            let name = self
                .timeline
                .bar
                .control(&self.ui, key)
                .map(|(_, text)| text)
                .unwrap_or_default();
            let title = if key == "native" {
                self.shortcuts
                    .buttons(&self.rail)
                    .find_map(|(id, folder)| {
                        (id == entity).then(|| {
                            format!(
                                "{} · {} {}",
                                folder.name,
                                folder.session.account.adapter,
                                folder.session.account.local
                            )
                        })
                    })
                    .unwrap_or_else(|| label.to_owned())
            } else if key == "send" && self.flow.search.is_none() {
                format!(
                    "Send from {}",
                    self.chats[&self.accounts.rows[&self.flow.active.unwrap()]].source()
                )
            } else if key == "action" {
                name
            } else {
                label.to_owned()
            };
            trees.push(self.ui.accessible_button(entity, title, None));
        }
        self.ui.accessibility(window, "Uvvy", trees);
    }

    fn access(&mut self, request: a11y::Request, host: &mut HostContext<'_>) {
        if request.action == a11y::Action::Click
            && let Some((_, action, _)) = self
                .inline_buttons()
                .into_iter()
                .find(|(id, _, _)| *id == request.owner)
        {
            self.activate_inline(action);
            return;
        }
        if request.action == a11y::Action::Click
            && let Some((_, key, _)) = self
                .timeline
                .media_buttons()
                .into_iter()
                .find(|(owner, _, _)| *owner == request.owner)
        {
            self.timeline.select_message(key);
            self.card_action(rich::Action::Photo);
            return;
        }
        if request.action == a11y::Action::Click
            && let Some((_, key, _)) = self
                .controls()
                .into_iter()
                .find(|(id, _, _)| *id == request.owner)
        {
            self.click(request.owner, key);
            return;
        }
        if request.owner == self.list.root.0 && self.left_visible() {
            if let Some(ListRequest::List(action)) = self.list.accessible_request(request, None) {
                self.done();
                self.focus(Focus::Inbox);
                if let Some(row) = self.list.apply(action) {
                    self.open(row);
                }
            }
        } else if self.flow.active.is_some() {
            if request.owner == self.timeline.list.root.0 {
                if let Some(ListRequest::List(action)) =
                    self.timeline.list.accessible_request(request, None)
                {
                    self.done();
                    self.focus(Focus::History);
                    if self.timeline.list.apply(action).is_some() {
                        self.action();
                    }
                }
            } else if (self.writable() || self.flow.search.is_some())
                && self
                    .timeline
                    .field
                    .accessible_request(&mut self.ui, request, host.clipboard)
            {
                self.focus(if self.flow.search.is_some() {
                    Focus::Search
                } else {
                    Focus::Composer
                });
                self.edited();
            }
        }
    }
}
