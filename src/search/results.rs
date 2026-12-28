use super::*;

pub(super) fn account_name(app: &Inbox, s: Session) -> String {
    app.chats
        .values()
        .find(|c| c.target.session == s)
        .map(|c| c.account.label.to_owned())
        .unwrap_or_else(|| format!("{} · {}", s.account.adapter, s.account.local))
}

pub fn message_fields<'a>(
    message: &'a domain::Message,
    account: &'a str,
    labels: &'a str,
) -> Fields<'a> {
    Fields {
        sender: &message.sender,
        account,
        thread: message.thread_root.or(Some(message.id)),
        timestamp: message.timestamp,
        tags: labels,
        media: if message.has_photo && message.media.is_empty() {
            "photo"
        } else if message.media.is_empty() {
            "text"
        } else {
            &message.media
        },
        ..Default::default()
    }
}

impl Inbox {
    pub(super) fn collect_results(&mut self) {
        let mut rows = Vec::new();
        let f = &self.finder;
        let q = Query::new(&f.query);
        match &f.mode {
            Mode::Filters => {
                for (keyword, caption, scopes) in [
                    (
                        "account:",
                        "Account · name or protocol/slot",
                        &[
                            All, Chats, Messages, History, Folders, Contacts, Members, Admins,
                            Banned, Blocked,
                        ][..],
                    ),
                    ("#", "Exact hashtag", &[All, Messages, History]),
                    ("from:", "Sender name or handle", &[All, Messages, History]),
                    ("tag:", "Personal label", &[All, Chats, Messages, History]),
                    ("folder:", "Native folder or tag", &[All, Chats]),
                    ("is:unread", "Unread chats", &[All, Chats]),
                    ("is:pinned", "Pinned chats", &[All, Chats]),
                    ("is:muted", "Muted chats", &[All, Chats]),
                    ("is:archived", "Archived chats", &[All, Chats]),
                    ("is:draft", "Drafts", &[All, Chats]),
                    (
                        "date:",
                        "Calendar day · YYYY-MM-DD in UTC",
                        &[All, Messages, History],
                    ),
                    (
                        "after:",
                        "After date · YYYY-MM-DD",
                        &[All, Messages, History],
                    ),
                    (
                        "before:",
                        "Before date · YYYY-MM-DD",
                        &[All, Messages, History],
                    ),
                    (
                        "type:",
                        "Media · photo, video, audio, file, text…",
                        &[All, Messages, History],
                    ),
                    ("thread:", "Thread ID", &[All, Messages, History]),
                    (
                        "role:",
                        "Role · member, admin, banned, blocked",
                        &[Members, Admins, Banned, Blocked, Contacts],
                    ),
                    ("pack:", "Pack name", &[Emoji, Gifs, Stickers]),
                    ("is:recent", "Recently used", &[Emoji, Gifs, Stickers]),
                    ("is:favorite", "Favorites", &[Emoji, Gifs, Stickers]),
                ] {
                    if scopes.contains(&f.scope) {
                        rows.push(Hit::new(Target::Action(keyword.into()), caption, keyword));
                    }
                }
            }
            Mode::Scopes => {
                for scope in SCOPES {
                    rows.push(Hit::new(
                        Target::Scope(scope),
                        scope.title(),
                        match scope {
                            History | Members | Admins | Banned => "Open conversation",
                            Saved => "Uvvy · local to this device",
                            Folders => "Native folders, Spaces and room tags",
                            Emoji | Stickers | Gifs => "Keyword, pack, recent or favorite",
                            _ => "Across accounts",
                        },
                    ));
                }
            }
            Mode::Sources => {
                for &session in self.accounts.store.streams.keys() {
                    #[cfg(feature = "live")]
                    let description = if let Some(live) = &self.live {
                        let Some((description, _)) = live.search_source(session, f.scope) else {
                            continue;
                        };
                        description
                    } else {
                        "Local fixture · no network"
                    };
                    #[cfg(not(feature = "live"))]
                    let description = "Local fixture · no network";
                    if f.scope.needs_chat()
                        && self.flow.active.is_none_or(|id| id.session != session)
                    {
                        continue;
                    }
                    let name = account_name(self, session);
                    let source = f.sources.get(&session);
                    let action = match source {
                        Some(s) if s.pending => "Loading…",
                        Some(s) if s.error.is_some() => "Retry",
                        Some(s) if !s.next.is_empty() => "Next page",
                        _ => "Request",
                    };
                    let description = source.and_then(|s| s.error).unwrap_or(description);
                    let target = if f.scope.needs_chat() {
                        format!(
                            "{name} · {}",
                            self.chats[&self.accounts.rows[&self.flow.active.unwrap()]].name
                        )
                    } else {
                        name
                    };
                    rows.push(Hit::new(
                        Target::Source(session),
                        format!("{action} · {target}"),
                        description,
                    ));
                }
            }
            Mode::Manage => self.management(&mut rows),
            Mode::Results => {
                if f.scope.needs_chat() && self.flow.active.is_none() {
                    self.finder.note = "Open a chat first".into();
                } else {
                    self.local_results(&q, &mut rows);
                    let f = &self.finder;
                    let media_filters = q.filters_only();
                    for (&session, source) in &f.sources {
                        let name = account_name(self, session);
                        for item in &source.hits {
                            let mut hit = item.clone();
                            match &item.target {
                                Target::Item(_, Stickers | Gifs, key) | Target::Emoji(key) => {
                                    f.media_flags(&mut hit, key)
                                }
                                Target::Chat(id) => {
                                    hit.label_key = Some(f.key(*id, None));
                                    hit.tags = f.labels(*id, None).into();
                                }
                                Target::Message(id, msg) => {
                                    let message = domain::Message::text(*msg, "");
                                    hit.label_key = Some(f.key(*id, Some(&message)));
                                    hit.tags = f.labels(*id, Some(&message)).into();
                                }
                                _ => {}
                            }
                            let query = if matches!(f.scope, Stickers | Emoji) {
                                &media_filters
                            } else {
                                &q
                            };
                            if hit.matches(query, &name) {
                                hit.detail = summary(&[&name, &hit.tags, &hit.detail]);
                                rows.push(hit);
                            }
                        }
                    }
                    if matches!(f.scope, All | Chats | Messages) {
                        rows.sort_by_key(|r| matches!(r.target, Target::Message(..)));
                    }
                }
            }
            _ => {}
        }
        let f = &mut self.finder;
        f.rows.clear();
        f.list_order.clear();
        let accounts: BTreeMap<_, _> = self
            .chats
            .values()
            .map(|chat| (chat.target.session, chat.account))
            .collect();
        for mut row in rows {
            let session = match &row.target {
                Target::Chat(id) | Target::Message(id, _) => Some(id.session),
                Target::Item(s, ..) | Target::Folder(s, ..) | Target::Source(s) => Some(*s),
                _ => None,
            };
            row.origin = session.and_then(|s| accounts.get(&s).copied());
            f.put(row);
        }
        let panel = f.panel.as_mut().unwrap();
        panel.list.replace(f.list_order.iter().map(|&k| (k, 62.)));
        if f.reset {
            panel.list.apply(ListAction::First);
            if matches!(f.mode, Mode::Results)
                && let Some(key) = f
                    .origin
                    .take()
                    .and_then(|id| f.keys.get(&id).copied())
                    .filter(|k| f.rows.contains_key(k))
            {
                panel.list.apply(ListAction::Select(key));
            }
        }
        f.keys.retain(|_, k| f.rows.contains_key(k));
        f.reset = false;
        f.dirty = false;
    }

    fn local_results(&self, q: &Query, out: &mut Vec<Hit>) {
        let f = &self.finder;
        let scope = f.scope;
        if scope == Saved {
            for (name, kind, text) in &f.book.saved {
                let h = Hit::new(
                    Target::Saved(name.clone()),
                    name,
                    format!("Uvvy · {} · {text}", kind.title()),
                );
                if h.matches(q, "") {
                    out.push(h);
                }
            }
            return;
        }
        if scope == Emoji {
            for emoji in emojis::iter() {
                let icon = emoji.as_str();
                let mut h = Hit::new(
                    Target::Emoji(icon.into()),
                    format!("{icon}   {}", emoji.name()),
                    emoji.shortcodes().collect::<Vec<_>>().join(" · "),
                );
                h.pack = format!("{:?}", emoji.group());
                f.media_flags(&mut h, icon);
                if h.matches(q, "") {
                    out.push(h);
                }
            }
            return;
        }
        let mut groups = BTreeSet::new();
        for chat in self.chats.values() {
            let id = chat.target;
            if scope.needs_chat() && self.flow.active != Some(id) {
                continue;
            }
            let session = id.session;
            let name = chat.account.label;
            let empty = Metadata::default();
            let meta = f.metadata.get(&id).unwrap_or(&empty);
            let folder = meta.groups.join(" · ");
            if scope == Folders && !f.sources.get(&session).is_some_and(|s| !s.hits.is_empty()) {
                for group in &meta.groups {
                    if groups.insert((session, group.clone())) {
                        let h = Hit::new(
                            Target::Folder(session, 0, group.clone()),
                            group,
                            format!("{name} · {group}"),
                        );
                        if h.matches(q, name) {
                            out.push(h);
                        }
                    }
                }
            }
            if matches!(scope, All | Chats) || scope == Contacts && meta.flags.contains("contact") {
                let tags = f.labels(id, None);
                let flags = format!(
                    "{} {} {}",
                    meta.flags,
                    if chat.unread > 0 { "unread" } else { "" },
                    if chat.draft.is_empty() { "" } else { "draft" }
                );
                if q.matches(
                    &[
                        &chat.name,
                        &meta.handle,
                        &chat.preview,
                        &chat.draft,
                        name,
                        tags,
                        &folder,
                    ],
                    Fields {
                        account: name,
                        flags: &flags,
                        tags,
                        folder: &folder,
                        ..Default::default()
                    },
                ) {
                    let mut h = Hit::new(
                        Target::Chat(id),
                        &chat.name,
                        summary(&[name, &meta.handle, tags, &folder, &chat.preview]),
                    );
                    h.label_key = Some(f.key(id, None));
                    out.push(h);
                }
            }
            if !matches!(scope, All | Messages | History) || scope == All && f.query.is_empty() {
                continue;
            }
            let Some(room) = self.accounts.store.room(id) else {
                continue;
            };
            for m in room.ordered().rev() {
                let body = match &m.body {
                    domain::Body::Text(_)
                    | domain::Body::Formatted(_)
                    | domain::Body::Media(_)
                    | domain::Body::Poll(_) => m.body.summary(),
                    domain::Body::Unsupported if !m.media.is_empty() => &m.media,
                    _ => continue,
                };
                self.message_hit(q, chat, m, body, out);
            }
        }
        if !self.connected_mode() {
            self.fixture_directory(q, out);
        }
    }

    fn message_hit(
        &self,
        q: &Query,
        chat: &model::Chat,
        m: &domain::Message,
        body: &str,
        out: &mut Vec<Hit>,
    ) {
        let id = chat.target;
        let f = &self.finder;
        let tags = f.labels(id, Some(m));
        let name = chat.account.label;
        let fields = message_fields(m, name, tags);
        if q.matches(&[body, &m.sender, tags], fields) {
            let mut h = Hit::new(
                Target::Message(id, m.id),
                body,
                summary(&[name, &chat.name, &m.sender, tags]),
            );
            h.timestamp = m.timestamp;
            h.label_key = Some(f.key(id, Some(m)));
            out.push(h);
        }
    }

    fn fixture_directory(&self, q: &Query, out: &mut Vec<Hit>) {
        let scope = self.finder.scope;
        for &s in self.accounts.store.streams.keys() {
            if scope.needs_chat() && self.flow.active.is_none_or(|id| id.session != s) {
                continue;
            }
            let name = account_name(self, s);
            let data: &[(&str, &str, &str)] = match scope {
                Folders => &[("Weekend", "Local fixture", "")],
                Members | Contacts | Admins | Banned | Blocked => &[
                    ("Iris", "@iris", "admin"),
                    ("Sam", "@sam", "member"),
                    ("Rae", "@rae", "banned"),
                    ("Lee", "@lee", "blocked"),
                    ("José", "@jose", "member"),
                    ("Ada", "@ada", "member"),
                    ("Mina", "@mina", "member"),
                    ("Nora", "@nora", "member"),
                ],
                Gifs => &[("Waving hello", "👋", "Greetings")],
                Stickers => &[("Coffee break", "☕", "Weekend")],
                _ => continue,
            };
            for &(title, handle, role) in data {
                if !match scope {
                    Members => matches!(role, "member" | "admin"),
                    Admins => role == "admin",
                    Banned => role == "banned",
                    Blocked => role == "blocked",
                    _ => true,
                } {
                    continue;
                }
                let mut h = Hit::new(
                    Target::Item(s, scope, handle.into()),
                    title,
                    summary(&[&name, handle, role]),
                );
                h.role = role.into();
                h.pack = role.into();
                if matches!(scope, Gifs | Stickers) {
                    self.finder.media_flags(&mut h, handle);
                }
                if h.matches(q, &name) {
                    out.push(h);
                }
            }
        }
    }
}

fn summary(parts: &[&str]) -> String {
    parts
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| s.lines().next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" · ")
}
impl Finder {
    fn media_flags(&self, h: &mut Hit, key: &str) {
        if self.book.favorites.iter().any(|s| s == key) {
            h.flags.push_str("favorite ");
            h.detail.insert_str(0, "★ ");
        }
        if self.book.recent.iter().any(|s| s == key) {
            h.flags.push_str("recent");
        }
    }
}
