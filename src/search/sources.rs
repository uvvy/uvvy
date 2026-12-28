use super::*;

#[cfg(feature = "live")]
#[derive(Clone)]
pub enum FolderChange {
    Create(u64, String),
    Rename(i32, String),
    Earlier(i32),
    Toggle(i32, u64),
}

impl Inbox {
    pub(crate) fn lookup(&mut self, session: Session) {
        #[cfg(feature = "live")]
        if let Some(live) = &self.live
            && live.search_source(session, self.finder.scope).is_none()
        {
            return;
        }
        let f = &mut self.finder;
        let s = f.sources.entry(session).or_default();
        if s.pending {
            return;
        }
        s.pending = true;
        s.error = None;
        #[cfg(feature = "live")]
        if let Some(live) = &mut self.live {
            let req = Lookup {
                generation: f.generation,
                scope: f.scope,
                room: self
                    .flow
                    .active
                    .filter(|r| r.session == session)
                    .map(|r| r.local),
                cursor: s.next.clone(),
                text: if live
                    .search_source(session, f.scope)
                    .is_some_and(|(_, sends_query)| sends_query)
                {
                    Query::new(&f.query).remote_text()
                } else {
                    String::new()
                },
            };
            if !live.command(session, live::Request::Lookup(req)) {
                s.pending = false;
                s.error = Some("Unavailable · retry");
            }
        } else {
            s.pending = false;
        }
        #[cfg(not(feature = "live"))]
        {
            s.pending = false;
        }
        f.mode(&mut self.ui, Mode::Results, None);
    }

    pub(super) fn management(&self, rows: &mut Vec<Hit>) {
        #[cfg(feature = "live")]
        if let Some(live) = &self.live {
            if let Some(id) = self.flow.active
                && live.search_source(id.session, Folders).is_some()
            {
                rows.push(Hit::new(
                    Target::Action("create".into()),
                    "Create native folder",
                    format!(
                        "{} · Include {}",
                        results::account_name(self, id.session),
                        self.chats[&self.accounts.rows[&id]].name
                    ),
                ));
            }
            if let Some(Target::Folder(s, id, name)) = &self.finder.origin
                && *id != 0
            {
                for (key, label) in [
                    ("rename", "Rename"),
                    ("earlier", "Move up"),
                    ("toggle", "Toggle open chat membership"),
                ] {
                    if key == "toggle" && self.flow.active.is_none_or(|c| c.session != *s) {
                        continue;
                    }
                    rows.push(Hit::new(
                        Target::Action(key.into()),
                        format!("{label} · {name}"),
                        format!("Apply on {}", results::account_name(self, *s)),
                    ));
                }
            }
        }
        if rows.is_empty() {
            rows.push(Hit::new(
                Target::Action(String::new()),
                "Choose a native folder in Sources",
                "Open a Telegram chat to create a folder",
            ));
        }
    }

    pub(super) fn native_action(&mut self, _action: &str) {
        #[cfg(feature = "live")]
        {
            let f = &mut self.finder;
            if _action == "create"
                && let Some(id) = self.flow.active
            {
                f.mode(&mut self.ui, Mode::Create(id.session, id.local), Some(""));
            } else if let Some(Target::Folder(s, id, name)) = f.origin.clone() {
                match _action {
                    "rename" => f.mode(&mut self.ui, Mode::Rename(s, id), Some(&name)),
                    "earlier" => self.folder_change(s, FolderChange::Earlier(id)),
                    "toggle" => {
                        if let Some(room) = self.flow.active.filter(|r| r.session == s) {
                            self.folder_change(s, FolderChange::Toggle(id, room.local));
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    #[cfg(feature = "live")]
    pub(super) fn folder_change(&mut self, s: Session, op: FolderChange) {
        let f = &mut self.finder;
        f.mode(&mut self.ui, Mode::Results, None);
        let source = f.sources.entry(s).or_default();
        if source.pending {
            return;
        }
        source.pending = self
            .live
            .as_mut()
            .is_some_and(|l| l.command(s, live::Request::Folder(f.generation, op)));
        if !source.pending {
            source.error = Some("Account unavailable");
        }
    }
}
