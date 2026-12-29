//! Offline accounts normalized at the same boundary as live adapters.
use crate::{
    domain::*,
    model::{Chat, Identity},
};
use std::collections::BTreeMap;

struct Telegram;
struct Matrix;

trait Protocol {
    fn challenge(&self) -> Connection;
    fn populate(&self, chat: &Chat, initial: &mut Room);
}

impl Protocol for Telegram {
    fn challenge(&self) -> Connection {
        Connection::Code
    }
    fn populate(&self, chat: &Chat, initial: &mut Room) {
        match chat.key {
            4 => initial.access = Access::ReadOnly,
            11 => initial.messages.get_mut(&10).unwrap().body = Body::Unsupported,
            _ => {}
        }
    }
}

impl Protocol for Matrix {
    fn challenge(&self) -> Connection {
        Connection::Browser
    }
    fn populate(&self, chat: &Chat, initial: &mut Room) {
        match chat.key {
            6 => initial.access = Access::Invited,
            8 => initial.messages.get_mut(&10).unwrap().body = Body::Encrypted,
            10 => initial.messages.get_mut(&10).unwrap().body = Body::Redacted,
            _ => {}
        }
    }
}

struct Fixture<P> {
    session: Session,
    issued: u64,
    next_message: u64,
    protocol: P,
}

pub trait Feed: Adapter {
    fn emit(&mut self, local: u64, change: Change) -> Packet;
    fn open(&mut self, chat: &Chat) -> Packet;
    fn incoming(&mut self, local: u64) -> Packet;
    fn resume(&mut self, last: u64);
    fn status(&mut self, state: Connection) -> Packet {
        self.emit(0, Change::Connection(state))
    }
}

fn feed<P: Protocol + 'static>(session: Session, protocol: P) -> Box<dyn Feed> {
    Box::new(Fixture::<P> {
        session,
        issued: 0,
        next_message: 100,
        protocol,
    })
}

pub fn telegram(session: Session) -> Box<dyn Feed> {
    feed(session, Telegram)
}
pub fn matrix(session: Session) -> Box<dyn Feed> {
    feed(session, Matrix)
}

impl<P: Protocol> Feed for Fixture<P> {
    fn open(&mut self, chat: &Chat) -> Packet {
        let mut initial = room(&chat.name, &chat.preview, chat.unread);
        self.protocol.populate(chat, &mut initial);
        let mut last = initial.messages.remove(&10).unwrap();
        last.sender = last
            .body
            .summary()
            .split_once(" · ")
            .map_or("Update", |(sender, _)| sender)
            .to_owned();
        initial.merge(Message { id: 100, ..last });
        self.emit(chat.target.local, Change::Open(initial))
    }
    fn emit(&mut self, local: u64, change: Change) -> Packet {
        self.issued += 1;
        Packet {
            target: Conversation {
                session: self.session,
                local,
            },
            seq: self.issued,
            change,
        }
    }
    fn resume(&mut self, last: u64) {
        self.next_message = self.next_message.max(last);
    }
    fn incoming(&mut self, local: u64) -> Packet {
        self.next_message += 1;
        self.emit(
            local,
            Change::Message(Message::text(
                self.next_message,
                format!("New message {}", self.next_message - 100),
            )),
        )
    }
}

impl<P: Protocol> Adapter for Fixture<P> {
    fn session(&self) -> Session {
        self.session
    }
    fn challenge(&self) -> Connection {
        self.protocol.challenge()
    }
    fn post(&mut self, reply: Reply, thread_root: Option<u64>) -> Packet {
        self.next_message += 1;
        let mut message = Message::text(self.next_message, reply.text);
        message.reply_to = reply.parent;
        message.thread_root = thread_root;
        self.emit(reply.target.local, Change::Posted(message))
    }
}

pub fn room(name: &str, preview: &str, unread: u32) -> Room {
    Room {
        name: name.into(),
        access: Access::Member,
        unread,
        messages: [(10, Message::text(10, preview))].into(),
        page_generation: 0,
        order: Vec::new(),
    }
}

#[derive(Default)]
pub struct Accounts {
    pub store: Store,
    pub sources: BTreeMap<Session, Box<dyn Feed>>,
    pub rows: BTreeMap<Conversation, u64>,
}

impl Accounts {
    pub fn mixed() -> (Self, BTreeMap<u64, Chat>) {
        let mut accounts = Self::default();
        let mut chats = BTreeMap::new();
        for (kind, mut chat) in fixtures() {
            let session = chat.target.session;
            let source = accounts.sources.entry(session).or_insert_with(|| {
                let mut source = match kind {
                    Kind::Personal => telegram(session),
                    Kind::Work | Kind::Community => matrix(session),
                };
                accounts.store.attach(session);
                accounts.store.receive(source.status(source.challenge()));
                accounts.store.receive(source.status(Connection::Online));
                source
            });
            accounts.store.receive(source.open(&chat));
            accounts.rows.insert(chat.target, chat.key);
            chat.refresh(&accounts.store);
            chats.insert(chat.key, chat);
        }
        (accounts, chats)
    }
    pub fn remove(&mut self, session: Session) {
        self.store.streams.remove(&session);
        self.sources.remove(&session);
        self.rows.retain(|target, _| target.session != session);
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Personal,
    Work,
    Community,
}

impl Kind {
    fn id(self) -> AccountId {
        let (adapter, local) = match self {
            Self::Personal => ("telegram", 1),
            Self::Work => ("matrix", 1),
            Self::Community => ("matrix", 2),
        };
        AccountId { adapter, local }
    }
    fn identity(self) -> Identity {
        let (label, badge, tint) = match self {
            Self::Personal => ("Telegram · Personal", "T", "#2870cf"),
            Self::Work => ("Matrix · Work", "M", "#087863"),
            Self::Community => ("Matrix · Community", "C", "#8950b5"),
        };
        Identity { label, badge, tint }
    }
}

fn fixtures() -> impl Iterator<Item = (Kind, Chat)> {
    use Kind::*;
    let rows = [
        (
            Personal,
            "Field notes",
            "FN",
            "#6554bd",
            "Iris · Meet at the trailhead?",
            "10:42",
            3,
        ),
        (
            Work,
            "Syna design",
            "SD",
            "#176b65",
            "Nora · Here are the new icons",
            "10:38",
            6,
        ),
        (
            Community,
            "Field notes",
            "FN",
            "#9d4e38",
            "Sam · Two new walking routes",
            "10:24",
            0,
        ),
        (
            Personal,
            "Trail news",
            "TN",
            "#375c96",
            "The train leaves at eleven",
            "09:56",
            1,
        ),
        (
            Work,
            "Release team",
            "RT",
            "#844375",
            "Ana · All checks passed",
            "09:31",
            0,
        ),
        (
            Community,
            "Local makers",
            "LM",
            "#226b88",
            "Eli · Workshop on Thursday",
            "09:12",
            0,
        ),
        (
            Personal,
            "Mara Silva",
            "MS",
            "#8d602b",
            "See you tomorrow!",
            "08:53",
            2,
        ),
        (
            Work,
            "Library",
            "LB",
            "#5e6791",
            "Lee · Reading list updated",
            "08:20",
            0,
        ),
        (
            Personal,
            "Kitchen club",
            "KC",
            "#a14e61",
            "Jo · Fresh bread this morning",
            "08:04",
            0,
        ),
        (
            Community,
            "Night sky",
            "NS",
            "#454795",
            "Ada · Clear skies tonight",
            "07:45",
            0,
        ),
    ];
    let mut ids = BTreeMap::new();
    (0..1000).map(move |i| {
        let (account, name, initials, color, preview, time, unread) = rows[i % rows.len()];
        let session = Session {
            account: account.id(),
            generation: 1,
        };
        let next = ids.entry(session).or_insert(0);
        *next += 1;
        (
            account,
            Chat {
                target: Conversation {
                    session,
                    local: *next,
                },
                offline: false,
                key: i as u64 + 1,
                account: account.identity(),
                initials: initials.into(),
                tag: String::new(),
                color,
                preview: preview.into(),
                draft: String::new(),
                unread,
                name: if i < rows.len() {
                    name.into()
                } else {
                    format!("{name} {}", i / rows.len() + 1)
                },
                time: if i < rows.len() { time } else { "Earlier" }.into(),
            },
        )
    })
}

pub fn sample_chats() -> impl Iterator<Item = Chat> {
    fixtures().map(|(_, chat)| chat)
}

// The first page is cached. Older pages arrive separately so prepending
// and restoring a reader do not rely on complete history being mounted.
pub fn history(first: u64, end: u64) -> Vec<Message> {
    let lines = [
        "Where should we meet?",
        "The north entrance is open again.",
        "I’ll pin the route here. Follow the river until you reach the wooden footbridge and then take the path on the left.",
        "I have the map and a spare charger.",
        "Can we leave a little earlier?",
        "Yes, that works for me.",
        "A few notes for the weekend #plans",
        "Let’s keep this thread for updates.",
    ];
    (first..end)
        .map(|id| {
            let mut m = Message::text(id, lines[id as usize % lines.len()]);
            m.timestamp = 1_798_329_600 + id as i64 * 60;
            m.sender = if id.is_multiple_of(2) { "Iris" } else { "Sam" }.into();
            if id == 94 {
                m.body = crate::rich::Rich::markdown(
                    "**Route update** · Meet at the *north* entrance. Bring `map.gpx`.",
                );
            }
            if id == 95 {
                use crate::rich::{Choice, Poll};
                m.media = "poll".into();
                m.body = Body::Poll(Box::new(Poll {
                    question: "When should we set off?".into(),
                    choices: ["08:00", "09:00", "10:00"]
                        .into_iter()
                        .enumerate()
                        .map(|(i, text)| Choice {
                            id: i.to_string(),
                            text: text.into(),
                            votes: Some([2, 4, 1][i]),
                            chosen: false,
                        })
                        .collect(),
                    closed: false,
                    limit: 1,
                }));
            }
            if id == 99 {
                m.reactions.push(crate::rich::Reaction {
                    emoji: "👍".into(),
                    count: 2,
                    mine: false,
                });
            }
            if id == 92 || id == 93 {
                m.has_photo = true;
                m.album = 2;
                m.dimensions = Some((480, 128));
                m.sender = "Iris".into();
                m.media = "photo".into();
            }
            if id == 92 {
                m.body = Body::Text("Elevation profile · North ridge".into());
            }
            if id == 93 {
                m.has_photo = true;
                m.body = Body::Text("The view from the ridge yesterday.".into());
            }
            if id == 98 {
                m.body = Body::Text("I’ll bring coffee. Who wants some? #plans".into());
            }
            if id == 99 {
                m.body = Body::Text("Count me in!".into());
                m.reply_to = Some(98);
                m.thread_root = Some(98);
            }
            m
        })
        .collect()
}
