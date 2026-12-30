//! Search only projects the loaded model. Explicit account requests cross
//! the adapter boundary separately, carrying the active query generation.
mod book;
mod input;
mod panel;
pub mod query;
mod results;
pub use results::message_fields;
mod sources;
use super::*;
pub use book::Book;
use domain::{Conversation, Session};
use panel::Panel;
use query::{Fields, Query};
use serde::{Deserialize, Serialize};
pub use sources::FolderChange;
use syna::a11y;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, Default)]
pub enum Scope {
    #[default]
    All,
    Chats,
    Messages,
    History,
    Folders,
    Contacts,
    Members,
    Admins,
    Banned,
    Blocked,
    Stickers,
    Gifs,
    Emoji,
    Saved,
}
use Scope::*;
const SCOPES: [Scope; 14] = [
    All, Chats, Messages, History, Folders, Contacts, Members, Admins, Banned, Blocked, Stickers,
    Gifs, Emoji, Saved,
];
impl Scope {
    fn title(self) -> &'static str {
        match self {
            All => "All results",
            Chats => "Chats",
            Messages => "Messages",
            History => "This chat",
            Folders => "Folders",
            Contacts => "Contacts",
            Members => "Members",
            Admins => "Admins",
            Banned => "Banned",
            Blocked => "Blocked",
            Stickers => "Stickers",
            Gifs => "GIFs",
            Emoji => "Emoji",
            Saved => "Saved filters",
        }
    }
    fn needs_chat(self) -> bool {
        matches!(self, History | Members | Admins | Banned)
    }
}

#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Metadata {
    pub native: String,
    pub handle: String,
    pub flags: String,
    pub groups: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    Chat(Conversation),
    Message(Conversation, u64),
    Item(Session, Scope, String),
    Folder(Session, i32, String),
    Saved(String),
    Emoji(String),
    Scope(Scope),
    Source(Session),
    Action(String),
}

#[derive(Clone)]
pub struct Hit {
    pub target: Target,
    pub title: String,
    pub detail: String,
    pub tags: String,
    pub flags: String,
    pub role: String,
    pub pack: String,
    pub sender: String,
    pub media: String,
    pub thread: Option<u64>,
    pub timestamp: i64,
    pub label_key: Option<String>,
    origin: Option<model::Identity>,
}
impl Hit {
    pub fn new(target: Target, title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            target,
            title: title.into(),
            detail: detail.into(),
            tags: String::new(),
            flags: String::new(),
            role: String::new(),
            pack: String::new(),
            sender: String::new(),
            media: String::new(),
            thread: None,
            timestamp: 0,
            label_key: None,
            origin: None,
        }
    }
    fn matches(&self, q: &Query, account: &str) -> bool {
        q.matches(
            &[
                &self.title,
                &self.detail,
                &self.tags,
                &self.sender,
                &self.pack,
                account,
            ],
            Fields {
                account,
                sender: &self.sender,
                media: &self.media,
                thread: self.thread,
                timestamp: self.timestamp,
                tags: &self.tags,
                flags: &self.flags,
                role: &self.role,
                pack: &self.pack,
                folder: &self.detail,
            },
        )
    }
}
#[derive(Clone)]
pub struct Lookup {
    pub generation: u64,
    pub scope: Scope,
    pub room: Option<u64>,
    pub text: String,
    pub cursor: String,
}
#[derive(Default)]
pub struct Page {
    pub hits: Vec<Hit>,
    pub next: String,
}
pub type Reply = Result<Page, &'static str>;

#[derive(Default)]
struct Source {
    pending: bool,
    next: String,
    error: Option<&'static str>,
    hits: Vec<Hit>,
}

#[derive(Default)]
enum Mode {
    #[default]
    Results,
    Scopes,
    Filters,
    Sources,
    Label(String),
    Save,
    Manage,
    Create(Session, u64),
    Rename(Session, i32),
}

#[derive(Default)]
pub struct Finder {
    pub(crate) panel: Option<Panel>,
    pub book: Book,
    writer: Option<book::Writer>,
    pub save_failed: bool,
    scope: Scope,
    mode: Mode,
    query: String,
    generation: u64,
    sources: BTreeMap<Session, Source>,
    rows: BTreeMap<u64, Hit>,
    keys: BTreeMap<Target, u64>,
    list_order: Vec<u64>,
    next_id: u64,
    dirty: bool,
    reset: bool,
    note: String,
    origin: Option<Target>,
    pub namespaces: BTreeMap<Session, String>,
    pub metadata: BTreeMap<Conversation, Metadata>,
    pub jump: Option<(Conversation, u64)>,
}

impl Finder {
    pub fn open(&self) -> bool {
        self.panel.is_some()
    }
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }
    fn change(&mut self) {
        self.generation += 1;
        self.sources.clear();
        self.note.clear();
        self.reset = true;
        self.dirty = true;
    }
    pub fn forget(&mut self, s: Session) {
        self.sources.remove(&s);
        self.namespaces.remove(&s);
        self.metadata.retain(|c, _| c.session != s);
        if self.jump.is_some_and(|(id, _)| id.session == s) {
            self.jump = None;
        }
        self.invalidate();
    }
    pub fn receive(&mut self, session: Session, generation: u64, result: Reply) {
        if self.generation != generation {
            return;
        }
        let Some(source) = self.sources.get_mut(&session) else {
            return;
        };
        if !source.pending {
            return;
        }
        source.pending = false;
        match result {
            Err(error) => source.error = Some(error),
            Ok(page) => {
                source.next = page.next;
                source.error = None;
                if self.scope == Folders {
                    source.hits.clear();
                }
                // Keep service order (including folder order) when a page
                // overlaps the previous one. Identities include the session.
                let mut indices: BTreeMap<_, _> = source
                    .hits
                    .iter()
                    .enumerate()
                    .map(|(i, h)| (h.target.clone(), i))
                    .collect();
                for hit in page.hits {
                    if let Some(&i) = indices.get(&hit.target) {
                        source.hits[i] = hit;
                    } else {
                        indices.insert(hit.target.clone(), source.hits.len());
                        source.hits.push(hit);
                    }
                }
            }
        }
        self.invalidate();
    }
    pub fn key(&self, id: Conversation, msg: Option<&domain::Message>) -> String {
        let local = id.local.to_string();
        let room = self
            .metadata
            .get(&id)
            .map(|m| m.native.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&local);
        let namespace = self
            .namespaces
            .get(&id.session)
            .map_or("fixtures", String::as_str);
        let message = msg.map(|m| {
            if m.native.is_empty() {
                m.id.to_string()
            } else {
                m.native.clone()
            }
        });
        let owner = id.session.account;
        blake3::hash(
            &serde_json::to_vec(&(namespace, owner.adapter, owner.local, room, message)).unwrap(),
        )
        .to_hex()
        .to_string()
    }
    pub fn labels(&self, id: Conversation, msg: Option<&domain::Message>) -> &str {
        if self.book.labels.is_empty() {
            return "";
        }
        self.book
            .labels
            .get(&self.key(id, msg))
            .map_or("", String::as_str)
    }
    fn put(&mut self, hit: Hit) {
        let key = *self.keys.entry(hit.target.clone()).or_insert_with(|| {
            self.next_id += 1;
            self.next_id
        });
        let mut hit = hit;
        if hit.timestamp != 0
            && let Some(date) = chrono::DateTime::from_timestamp(hit.timestamp, 0)
        {
            hit.detail = format!("{} · {}", date.format("%Y-%m-%d %H:%M UTC"), hit.detail);
        }
        if let std::collections::btree_map::Entry::Vacant(slot) = self.rows.entry(key) {
            self.list_order.push(key);
            slot.insert(hit);
        }
    }
    fn selected(&self) -> Option<&Hit> {
        self.rows.get(&self.panel.as_ref()?.list.selected()?)
    }
    pub fn start_writer(&mut self, address: Messenger<Mail>) {
        self.writer = book::Writer::start(&self.book, address);
    }
    fn persist(&mut self) {
        if let Some(writer) = &self.writer {
            writer.submit(&self.book);
        }
        self.invalidate();
    }
}

impl Inbox {
    pub fn label_message(&mut self, key: String) {
        self.show_search(Scope::Messages);
        let value = self
            .finder
            .book
            .labels
            .get(&key)
            .cloned()
            .unwrap_or_default();
        self.finder
            .mode(&mut self.ui, Mode::Label(key), Some(&value));
    }

    pub fn show_search(&mut self, scope: Scope) {
        if self.finder.open() {
            return;
        }
        self.done();
        let panel = Panel::new(&mut self.ui, self.root).expect("search field");
        let f = &mut self.finder;
        f.panel = Some(panel);
        f.scope = scope;
        f.mode = Mode::Results;
        f.query.clear();
        f.change();
        self.sync_focus();
    }
    pub(crate) fn close_search(&mut self) {
        let f = &mut self.finder;
        if let Some(panel) = f.panel.take() {
            panel.unmount(&mut self.ui);
        }
        f.mode = Mode::Results;
        f.origin = None;
        f.query.clear();
        f.change();
        f.rows.clear();
        f.keys.clear();
        f.list_order.clear();
        self.sync_focus();
    }
    pub fn search_field(&self) -> Option<&syna_text_field::MountedField> {
        self.finder.panel.as_ref().map(|p| &p.field)
    }
    pub fn draw_search(&mut self, frame: &mut Frame) {
        if !self.finder.open() {
            return;
        }
        if self.finder.dirty {
            self.collect_results();
        }
        let f = &mut self.finder;
        let mut panel = f.panel.take().unwrap();
        panel.draw(&mut self.ui, frame, self.size, f);
        f.panel = Some(panel);
    }
}

#[cfg(test)]
mod tests;
