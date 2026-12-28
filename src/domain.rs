//! The adapter boundary. Native identifiers are scoped to a session, and
//! message identifiers to a conversation. No SDK or widget types cross it.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct AccountId {
    pub adapter: &'static str,
    pub local: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Session {
    pub account: AccountId,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Conversation {
    pub session: Session,
    // Assigned by the adapter. Native string IDs can be interned here.
    pub local: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Connection {
    Code,
    Browser,
    Online,
    Offline,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Access {
    Member,
    ReadOnly,
    Invited,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Body {
    Text(String),
    Formatted(Box<crate::rich::Rich>),
    Poll(Box<crate::rich::Poll>),
    Media(String),
    Service(String),
    Redacted,
    Encrypted,
    Unsupported,
}

impl Body {
    pub fn summary(&self) -> &str {
        match self {
            Self::Text(text) | Self::Media(text) | Self::Service(text) => text,
            Self::Formatted(r) if r.hidden() => "Spoiler",
            Self::Formatted(r) => &r.text,
            Self::Poll(p) => &p.question,
            Self::Redacted => "Message deleted",
            Self::Encrypted => "Waiting for keys",
            Self::Unsupported => "Unsupported message",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Message {
    pub sender: String,
    #[serde(default)]
    pub timestamp: i64,
    #[serde(default)]
    pub media: String,
    #[serde(default)]
    pub native: String,
    #[serde(default)]
    pub own: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<crate::rich::Reaction>,
    #[serde(default)]
    pub album: i64,
    #[serde(default)]
    pub media_id: u64,
    #[serde(default)]
    pub dimensions: Option<(u32, u32)>,
    pub has_photo: bool,
    pub id: u64,
    pub revision: u64,
    pub reply_to: Option<u64>,
    pub thread_root: Option<u64>,
    pub body: Body,
}

impl Message {
    pub fn is_photo(&self) -> bool {
        (self.has_photo || self.media == "photo")
            && !matches!(self.body, Body::Redacted | Body::Encrypted)
    }
    pub fn text(id: u64, text: impl Into<String>) -> Self {
        Self {
            id,
            sender: String::new(),
            timestamp: 0,
            media: String::new(),
            native: String::new(),
            own: false,
            reactions: vec![],
            album: 0,
            media_id: 0,
            dimensions: None,
            has_photo: false,
            revision: 1,
            body: Body::Text(text.into()),
            reply_to: None,
            thread_root: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Room {
    pub name: String,
    pub access: Access,
    pub unread: u32,
    pub messages: BTreeMap<u64, Message>,
    // SDK timeline order is independent of the interned identifiers.
    pub order: Vec<u64>,
    pub page_generation: u64,
}

impl Room {
    pub fn ordered(&self) -> Box<dyn DoubleEndedIterator<Item = &Message> + '_> {
        if self.order.is_empty() {
            Box::new(self.messages.values())
        } else {
            Box::new(self.order.iter().filter_map(|key| self.messages.get(key)))
        }
    }
    pub fn merge(&mut self, message: Message) {
        if let Some(old) = self.messages.get(&message.id)
            && (old.body == Body::Redacted || old.revision >= message.revision)
        {
            return;
        }
        self.messages.insert(message.id, message);
    }
    pub fn preview(&self) -> &str {
        if self.access == Access::Invited {
            return "Invitation to join";
        }
        self.ordered().next_back().map_or("", |m| m.body.summary())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Connection(Connection),
    Open(Room),
    Access(Access),
    Message(Message),
    Posted(Message),
    RequestPage(u64),
    Page {
        generation: u64,
        messages: Vec<Message>,
    },
}

// Sequence numbers describe adapter emission order, independent of delivery.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Packet {
    pub target: Conversation,
    pub seq: u64,
    pub change: Change,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reply {
    pub target: Conversation,
    pub parent: Option<u64>,
    pub text: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Expired,
    Offline,
    Forbidden,
    MissingParent,
}

pub trait Adapter {
    fn session(&self) -> Session;
    fn challenge(&self) -> Connection;
    fn post(&mut self, reply: Reply, thread_root: Option<u64>) -> Packet;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub connection: Option<Connection>,
    pub rooms: BTreeMap<u64, Room>,
}

impl Account {
    pub fn apply(&mut self, local: u64, change: Change) {
        match change {
            Change::Connection(status) => self.connection = Some(status),
            Change::Open(room) => {
                self.rooms.entry(local).or_insert(room);
            }
            _ => {
                let Some(room) = self.rooms.get_mut(&local) else {
                    return;
                };
                match change {
                    Change::Message(message) => {
                        if !room.messages.contains_key(&message.id)
                            && message.body != Body::Redacted
                        {
                            room.unread = room.unread.saturating_add(1);
                        }
                        room.merge(message);
                    }
                    Change::Posted(message) => room.merge(message),
                    Change::Access(access) => room.access = access,
                    Change::RequestPage(generation) => {
                        room.page_generation = room.page_generation.max(generation)
                    }
                    Change::Page {
                        generation,
                        messages,
                    } if generation != 0 && generation == room.page_generation => {
                        for message in messages {
                            room.merge(message)
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct Stream {
    pub account: Account,
    pub applied: u64,
    pending: BTreeMap<u64, Packet>,
}

#[derive(Debug, Default)]
pub struct Store {
    pub streams: BTreeMap<Session, Stream>,
}

impl Store {
    pub fn attach(&mut self, session: Session) {
        self.streams.retain(|id, _| id.account != session.account);
        self.streams.insert(session, Stream::default());
    }

    // One delivery may close a gap and release changes to several rooms.
    pub fn receive(&mut self, packet: Packet) -> BTreeSet<u64> {
        let mut changed = BTreeSet::new();
        let Some(stream) = self.streams.get_mut(&packet.target.session) else {
            return changed;
        };
        if packet.seq <= stream.applied {
            return changed;
        }
        stream.pending.entry(packet.seq).or_insert(packet);
        while let Some(next) = stream.pending.remove(&(stream.applied + 1)) {
            if matches!(next.change, Change::Connection(_)) {
                changed.extend(stream.account.rooms.keys().copied());
            } else {
                changed.insert(next.target.local);
            }
            stream.account.apply(next.target.local, next.change);
            stream.applied += 1;
        }
        changed
    }

    pub fn room(&self, target: Conversation) -> Option<&Room> {
        self.streams
            .get(&target.session)?
            .account
            .rooms
            .get(&target.local)
    }

    // Recheck at dispatch. A permission change may have overtaken the composer.
    pub fn dispatch(&self, adapter: &mut dyn Adapter, reply: Reply) -> Result<Packet, Refusal> {
        let target = reply.target;
        if target.session != adapter.session() {
            return Err(Refusal::Expired);
        }
        let room = self.room(target).ok_or(Refusal::Expired)?;
        if self.streams[&target.session].account.connection != Some(Connection::Online) {
            return Err(Refusal::Offline);
        }
        if room.access != Access::Member {
            return Err(Refusal::Forbidden);
        }
        let root = match reply.parent {
            Some(id) => {
                let parent = room.messages.get(&id).ok_or(Refusal::MissingParent)?;
                Some(parent.thread_root.unwrap_or(parent.id))
            }
            None => None,
        };
        Ok(adapter.post(reply, root))
    }

    pub fn room_mut(&mut self, target: Conversation) -> Option<&mut Room> {
        self.streams
            .get_mut(&target.session)?
            .account
            .rooms
            .get_mut(&target.local)
    }
}
