use super::*;
use syna::edit::Edit;

impl Finder {
    pub fn editing(&self) -> bool {
        match self.mode {
            Mode::Save | Mode::Label(_) => true,
            #[cfg(feature = "live")]
            Mode::Create(..) | Mode::Rename(..) => true,
            _ => false,
        }
    }

    pub(super) fn mode(&mut self, ui: &mut Ui, mode: Mode, value: Option<&str>) {
        if matches!(self.mode, Mode::Results) {
            self.origin = self.selected().map(|h| h.target.clone());
        }
        self.note.clear();
        self.mode = mode;
        let field = &mut self.panel.as_mut().unwrap().field;
        field.preedit(ui, "", None);
        field.set_text(ui, value.unwrap_or(&self.query));
        self.reset = true;
        self.dirty = true;
    }
    pub(super) fn results(&mut self, ui: &mut Ui, scope: Scope, text: String) {
        // Pages fetched without sending query text are still useful as the
        // user filters, including banned and blocked people.
        let mut loaded = if self.scope == scope
            && matches!(scope, Members | Admins | Banned | Blocked | Gifs | Folders)
        {
            std::mem::take(&mut self.sources)
        } else {
            Default::default()
        };
        for source in loaded.values_mut() {
            source.pending = false;
        }
        self.scope = scope;
        self.query = text;
        self.mode(ui, Mode::Results, None);
        self.origin = None;
        self.change();
        self.sources = loaded;
    }
}

impl Inbox {
    fn search_click(&mut self, key: &str) {
        let f = &mut self.finder;
        match key {
            "close" if matches!(f.mode, Mode::Results) => self.close_search(),
            "close" => f.mode(&mut self.ui, Mode::Results, None),
            "scope" => f.mode(&mut self.ui, Mode::Scopes, None),
            "sources" => f.mode(&mut self.ui, Mode::Sources, None),
            "clear" if f.editing() => f.panel.as_mut().unwrap().field.set_text(&mut self.ui, ""),
            "clear" => f.results(&mut self.ui, f.scope, String::new()),
            "save" if f.scope == Saved => {
                if let Some(Target::Saved(name)) = f.selected().map(|h| h.target.clone()) {
                    f.book.saved.retain(|(n, _, _)| *n != name);
                    f.persist();
                }
            }
            "save" => f.mode(&mut self.ui, Mode::Save, Some("")),
            "label" => {
                let Some(hit) = f.selected() else { return };
                if let Some(key) = hit.label_key.clone() {
                    let value = f.book.labels.get(&key).cloned().unwrap_or_default();
                    f.mode(&mut self.ui, Mode::Label(key), Some(&value));
                } else if matches!(f.scope, Emoji | Gifs | Stickers)
                    && let Target::Emoji(icon) | Target::Item(_, _, icon) = hit.target.clone()
                {
                    if f.book.favorites.contains(&icon) {
                        f.book.favorites.retain(|s| s != &icon);
                    } else {
                        f.book.favorites.push(icon);
                    }
                    f.persist();
                }
            }
            "manage" if f.scope == Folders => f.mode(&mut self.ui, Mode::Manage, None),
            "manage" => f.mode(&mut self.ui, Mode::Filters, None),
            "more" if f.scope == History && matches!(f.mode, Mode::Results) => self.load_older(),
            "more" => self.choose_result(),
            _ => {}
        }
    }
    fn choose_result(&mut self) {
        let can_write = self.flow.active.is_some() && self.writable();
        if self.finder.editing() {
            self.apply_edit();
            return;
        }
        let Some(hit) = self.finder.selected().cloned() else {
            return;
        };
        let f = &mut self.finder;
        match hit.target {
            Target::Scope(scope) => f.results(&mut self.ui, scope, f.query.clone()),
            Target::Source(s) => self.lookup(s),
            Target::Saved(name) => {
                if let Some((_, scope, text)) =
                    f.book.saved.iter().find(|(n, _, _)| n == &name).cloned()
                {
                    f.results(&mut self.ui, scope, text);
                }
            }
            Target::Folder(s, _, name) => {
                let text = format!(
                    r#"account:{}/{} folder:"{}""#,
                    s.account.adapter, s.account.local, name
                );
                f.results(&mut self.ui, Chats, text);
            }
            Target::Chat(id) => self.open_hit(id, None),
            Target::Message(id, msg) => self.open_hit(id, Some(msg)),
            Target::Item(_, scope, key) if !matches!(scope, Stickers | Gifs) => {
                f.note = format!("{} · {key}", hit.title);
            }
            Target::Item(_, _, key) | Target::Emoji(key) => {
                f.book.recent.retain(|v| v != &key);
                f.book.recent.insert(0, key.clone());
                f.book.recent.truncate(80);
                f.persist();
                if f.scope == Emoji && can_write {
                    self.close_search();
                    self.focus(Focus::Composer);
                    self.timeline.field.commit_ime(&mut self.ui, &key);
                    self.edited();
                } else {
                    f.note = hit.title;
                }
            }
            Target::Action(token) if matches!(f.mode, Mode::Filters) => {
                let text = format!("{} {token}", f.query.trim())
                    .trim_start()
                    .to_owned();
                f.results(&mut self.ui, f.scope, text);
            }
            Target::Action(action) => self.native_action(&action),
        }
    }

    fn open_hit(&mut self, id: Conversation, msg: Option<u64>) {
        let Some(&row) = self.accounts.rows.get(&id) else {
            self.finder.note = "This chat is outside the loaded inbox".into();
            return;
        };
        self.close_search();
        if self.list.row_top(row).is_none() {
            self.folder(0);
        }
        self.list.apply(ListAction::Select(row));
        self.open(row);
        if let Some(msg) = msg {
            if self
                .accounts
                .store
                .room(id)
                .is_some_and(|room| room.messages.contains_key(&msg))
            {
                self.select_message(id, msg);
            } else {
                #[cfg(feature = "live")]
                if let Some(live) = &mut self.live
                    && live.command(id.session, live::Request::Around(id.local, msg))
                {
                    self.finder.jump = Some((id, msg));
                }
            }
        }
    }
    pub fn select_message(&mut self, id: Conversation, msg: u64) {
        let state = &self.flow.rooms[&id];
        let key = state
            .sends
            .iter()
            .find(|s| s.receipt == Some(msg))
            .map_or(msg, |s| s.key);
        self.timeline.list.apply(ListAction::Select(key));
    }

    fn apply_edit(&mut self) {
        let f = &mut self.finder;
        let value = f
            .panel
            .as_ref()
            .unwrap()
            .field
            .editor()
            .text()
            .trim()
            .to_owned();
        if value.is_empty() && !matches!(f.mode, Mode::Label(_)) {
            f.note = "Enter a name".into();
            return;
        }

        match &f.mode {
            Mode::Label(key) => {
                if value.is_empty() {
                    f.book.labels.remove(key);
                } else {
                    f.book.labels.insert(key.clone(), value);
                }
            }
            Mode::Save => {
                f.book.saved.retain(|(name, _, _)| name != &value);
                f.book.saved.push((value, f.scope, f.query.clone()));
            }
            #[cfg(feature = "live")]
            Mode::Create(s, room) => {
                let (s, room) = (*s, *room);
                return self.folder_change(s, FolderChange::Create(room, value));
            }
            #[cfg(feature = "live")]
            Mode::Rename(s, id) => {
                let (s, id) = (*s, *id);
                return self.folder_change(s, FolderChange::Rename(id, value));
            }
            _ => return,
        }
        f.mode(&mut self.ui, Mode::Results, None);
        f.persist();
    }

    pub fn search_input(&mut self, event: Event, host: &mut HostContext<'_>) -> bool {
        if !self.finder.open() {
            return false;
        }
        if self.finder.dirty {
            self.collect_results();
        }
        let f = &mut self.finder;
        let editing = f.editing();
        let main = matches!(f.mode, Mode::Results) && f.scope != Saved;
        let p = f.panel.as_mut().unwrap();
        let mut action = None;
        let mut choose = false;
        let event = match event {
            Event::Access(r) => {
                if r.owner == p.list.root.0 {
                    if let Some(ListRequest::List(a)) = p.list.accessible_request(r, None) {
                        choose = p.list.apply(a).is_some();
                    }
                } else if r.action == a11y::Action::Click
                    && let Some((_, k, _)) = p.buttons(&self.ui).find(|(e, _, _)| *e == r.owner)
                {
                    action = Some(k);
                } else {
                    p.field.accessible_request(&mut self.ui, r, host.clipboard);
                }
                None
            }
            e => Some(e),
        };
        if let Some(event) = event.as_ref() {
            match event {
                Event::Key {
                    key,
                    text,
                    pressed: true,
                    modifiers,
                    repeat,
                    ..
                } => {
                    use NamedKey::*;
                    let nav = match key {
                        Key::Named(Escape) => {
                            action = Some("close");
                            None
                        }
                        Key::Named(Enter) => {
                            choose = !*repeat;
                            None
                        }
                        Key::Named(ArrowDown) => Some(ListAction::Next),
                        Key::Named(ArrowUp) => Some(ListAction::Previous),
                        Key::Named(PageDown) => Some(ListAction::PageDown),
                        Key::Named(PageUp) => Some(ListAction::PageUp),
                        Key::Named(Tab) => {
                            action = Some("scope");
                            None
                        }
                        Key::Character(s)
                            if main
                                && (modifiers.control || modifiers.meta)
                                && !repeat
                                && matches!(
                                    s.to_ascii_lowercase().as_str(),
                                    "g" | "s" | "b" | "p"
                                ) =>
                        {
                            action = Some(match s.to_ascii_lowercase().as_str() {
                                "g" => "sources",
                                "s" => "save",
                                "b" => "label",
                                _ => "manage",
                            });
                            None
                        }
                        Key::Character(s)
                            if (modifiers.control || modifiers.meta)
                                && s.eq_ignore_ascii_case("l") =>
                        {
                            action = Some("clear");
                            None
                        }
                        _ => {
                            if let Some(op) =
                                host::editor_key(key, text.as_deref(), *modifiers, Edit::Commit)
                            {
                                p.field.command(&mut self.ui, op, host.clipboard);
                            }
                            None
                        }
                    };
                    if let Some(nav) = nav {
                        p.list.apply(nav);
                    }
                }
                Event::Commit(s) => p.field.commit_ime(&mut self.ui, s),
                Event::Preedit(s, range) => p.field.preedit(&mut self.ui, s, *range),
                Event::CancelIme => p.field.preedit(&mut self.ui, "", None),
                Event::Scroll(delta) => {
                    let y = match delta {
                        Scroll::Lines([_, y]) => y * 56.,
                        Scroll::Pixels([_, y]) => *y,
                    };
                    p.list.apply(ListAction::Scroll(-f64::from(y)));
                }
                Event::Pointer {
                    position, change, ..
                } => {
                    let pos = *position;
                    let contains = |e| {
                        self.ui.accessible_bounds(e).is_some_and(|b| {
                            pos[0] >= b.x
                                && pos[0] < b.x + b.size.width
                                && pos[1] >= b.y
                                && pos[1] < b.y + b.size.height
                        })
                    };
                    let hit = p.buttons(&self.ui).find(|(e, _, _)| contains(*e));
                    let local = [pos[0] - p.offset[0], pos[1] - p.offset[1]];
                    match change {
                        PointerChange::Down(PointerButton::Primary) => {
                            p.pressed = hit.map(|(e, _, _)| e);
                            p.selecting = contains(p.field.root());
                            if p.selecting {
                                p.field.point(&mut self.ui, pos, false, host.clipboard);
                            } else {
                                p.list.pointer(local, true);
                            }
                        }
                        PointerChange::Up(PointerButton::Primary) => {
                            p.selecting = false;
                            if let Some((e, k, _)) = hit
                                && p.pressed == Some(e)
                            {
                                action = Some(k);
                            }
                            choose = p.list.pointer(local, false).is_some();
                            p.pressed = None;
                        }
                        PointerChange::Move if p.selecting => {
                            p.field.point(&mut self.ui, pos, true, host.clipboard);
                        }
                        PointerChange::Cancel => {
                            p.selecting = false;
                            p.pressed = None;
                        }
                        _ => return true,
                    }
                }
                _ => return true,
            }
        }
        let text = p.field.editor().text();
        if !editing && text != f.query {
            let text = text.to_owned();
            f.results(&mut self.ui, f.scope, text);
        }
        if let Some(k) = action {
            self.search_click(k);
        } else if choose {
            self.choose_result();
        }
        host.request_redraw();
        true
    }
}
