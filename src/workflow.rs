//! Conversation state outlives both panes and every mounted row.
use crate::domain::{Conversation, Message, Room};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use syna::prelude::{KeyedList, ListAction};

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Focus {
    #[default]
    Inbox,
    History,
    Composer,
    Search,
}

#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Position {
    pub selected: Option<u64>,
    pub leading: Option<u64>,
    pub inset: f64,
}

impl Position {
    pub fn capture(list: &KeyedList) -> Self {
        let leading = list.key_at([1., 0.]);
        Self {
            selected: list.selected(),
            leading,
            inset: leading.and_then(|id| list.row_top(id)).unwrap_or_default(),
        }
    }
    pub fn restore(self, list: &mut KeyedList) {
        if let Some(id) = self.selected {
            list.apply(ListAction::Select(id));
        }
        if let Some(top) = self.leading.and_then(|id| list.row_top(id)) {
            list.apply(ListAction::Scroll(top - self.inset));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Delivery {
    Local,
    Pending,
    Confirmed,
    Failed,
    Uncertain,
    Review,
}
impl Delivery {
    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "Queued",
            Self::Pending => "Sending…",
            Self::Confirmed => "Delivered",
            Self::Failed => "Failed",
            Self::Uncertain => "Checking delivery",
            Self::Review => "Delivery unknown",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Send {
    pub key: u64,
    pub parent: Option<u64>,
    pub text: String,
    pub status: Delivery,
    pub receipt: Option<u64>,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Reading {
    pub draft: String,
    pub reply: Option<u64>,
    pub sends: Vec<Send>,
    pub position: Option<Position>,
    pub unread: Option<u64>,
    pub newer: u32,
    #[serde(skip)]
    pub revealed: BTreeMap<u64, u64>,
    #[serde(skip)]
    pub fail_next: bool,
    #[serde(skip)]
    pub lose_receipt: bool,
}

impl Reading {
    pub fn queue(&mut self) -> Option<u64> {
        if self.draft.trim().is_empty() {
            return None;
        }
        let key = (1 << 63) | (self.sends.len() as u64 + 1);
        self.sends.push(Send {
            key,
            text: std::mem::take(&mut self.draft),
            parent: self.reply.take(),
            status: Delivery::Local,
            receipt: None,
        });
        Some(key)
    }

    pub fn native(&self, key: u64) -> Option<u64> {
        if key < 1 << 63 {
            Some(key)
        } else {
            self.sends.iter().find(|s| s.key == key)?.receipt
        }
    }

    pub fn project(&self, room: &Room) -> Vec<Card> {
        let by_id: BTreeMap<_, _> = self
            .sends
            .iter()
            .filter_map(|s| Some((s.receipt?, s)))
            .collect();
        let mut cards: Vec<_> = room
            .ordered()
            .map(|message| {
                let mine = by_id.get(&message.id);
                let display = crate::rich::Presentation::project(
                    &message.body,
                    self.revealed.get(&message.id) == Some(&message.revision),
                    &message.reactions,
                );
                let name = if mine.is_some() || message.own {
                    "You"
                } else if message.sender.is_empty() {
                    "Update"
                } else {
                    &message.sender
                };
                let body = if message.media == "photo"
                    && matches!(&message.body, crate::domain::Body::Media(label) if label=="Photo")
                    && message.reactions.is_empty()
                {
                    String::new()
                } else if matches!(message.body, crate::domain::Body::Text(_))
                    && display.actions.is_empty()
                    && message.timestamp == 0
                {
                    display
                        .text
                        .strip_prefix(name)
                        .and_then(|rest| rest.strip_prefix(" · "))
                        .unwrap_or(&display.text)
                        .to_owned()
                } else {
                    display.text
                };
                let sub =
                    mine.map(|s| s.status.label())
                        .unwrap_or(if self.unread == Some(message.id) {
                            "First unread"
                        } else {
                            ""
                        });
                let key = mine.map_or(message.id, |s| s.key);
                Card {
                    key,
                    mine: mine.is_some() || message.own,
                    tiles: if message.is_photo() {
                        vec![crate::inline::Tile {
                            id: message.id,
                            key,
                            album: message.album,
                            dimensions: message.dimensions,
                            caption: 0..body.len(),
                        }]
                    } else {
                        vec![]
                    },
                    body,
                    spans: display.spans,
                    actions: display.actions,
                    author: name.into(),
                    detail: if message.timestamp > 0 {
                        let time = chrono::DateTime::from_timestamp(message.timestamp, 0)
                            .map(|t| t.format("%H:%M UTC").to_string())
                            .unwrap_or_default();
                        if sub.is_empty() {
                            time
                        } else {
                            format!("{sub} · {time}")
                        }
                    } else {
                        sub.into()
                    },
                    reply: quote(room, message.reply_to),
                }
            })
            .collect();
        for send in &self.sends {
            if send.status == Delivery::Confirmed
                || send
                    .receipt
                    .is_some_and(|id| room.messages.contains_key(&id))
            {
                continue;
            }
            cards.push(Card {
                mine: true,
                key: send.key,
                body: send.text.clone(),
                spans: vec![],
                actions: vec![],
                author: "You".into(),
                detail: send.status.label().into(),
                reply: quote(room, send.parent),
                tiles: vec![],
            });
        }
        cards
    }
}

pub fn quote(room: &Room, parent: Option<u64>) -> String {
    let Some(message) = parent.and_then(|id| room.messages.get(&id)) else {
        return String::new();
    };
    let line = message.body.summary().lines().next().unwrap_or_default();
    format!("↳ {}", crate::rich::excerpt(line, 44))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub mine: bool,
    pub key: u64,
    pub author: String,
    pub detail: String,
    pub body: String,
    pub spans: Vec<crate::rich::Span>,
    pub actions: Vec<(std::ops::Range<usize>, crate::rich::Action)>,
    pub reply: String,
    pub tiles: Vec<crate::inline::Tile>,
}

#[derive(Default)]
pub struct Search {
    pub query: String,
    pub origin: Position,
    pub focus: Focus,
    pub hits: Vec<u64>,
    pub index: usize,
}

impl Search {
    pub fn update(
        &mut self,
        cards: &[Card],
        room: &Room,
        chat: &crate::model::Chat,
        reading: &Reading,
        finder: &crate::search::Finder,
    ) {
        let query = crate::search::query::Query::new(&self.query);
        self.index = 0;
        self.hits.clear();
        if self.query.trim().is_empty() {
            return;
        }
        for card in cards.iter().rev() {
            let message = reading
                .native(card.key)
                .and_then(|id| room.messages.get(&id));
            let tags = message.map_or("", |m| finder.labels(chat.target, Some(m)));
            let fields = message.map_or_else(
                || crate::search::query::Fields {
                    sender: &card.author,
                    account: chat.account.label,
                    media: "text",
                    ..Default::default()
                },
                |m| crate::search::message_fields(m, chat.account.label, tags),
            );
            if query.matches(&[&card.body, &card.author, tags], fields) {
                self.hits.push(card.key);
            }
        }
    }
    pub fn step(&mut self, back: bool) -> Option<u64> {
        let n = self.hits.len();
        if n == 0 {
            return None;
        }
        self.index = (self.index + if back { n - 1 } else { 1 }) % n;
        Some(self.hits[self.index])
    }
}

#[derive(Default)]
pub struct Workflow {
    pub active: Option<Conversation>,
    pub rooms: BTreeMap<Conversation, Reading>,
    pub focus: Focus,
    pub search: Option<Search>,
    pub folder: usize,
    pub folders: [Position; 3],
}

#[derive(Serialize, Deserialize)]
pub struct CachedRoom {
    pub state: Reading,
    pub messages: Vec<Message>,
    pub unread: u32,
}
