//! Connected mode. Each account owns its SDK objects and its own ordered
//! command channel. Only the window consumes normalized notices.
mod avatars;
mod matrix;
mod photo;
pub use photo::{Photo, PhotoTarget};
mod panel;
mod projection;
mod qr;
mod telegram;
mod vault;

use super::*;
use crate::search;
use domain::{Access, AccountId, Message, Session};
use std::path::PathBuf;
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

pub type Result<T> = std::result::Result<T, &'static str>;
type Secret = Zeroizing<String>;

pub fn data_dir() -> Result<PathBuf> {
    dirs::data_local_dir()
        .map(|dir| dir.join("uvvy"))
        .ok_or("Missing application data directory")
}

pub enum Request {
    Forward {
        from: u64,
        id: u64,
        to: u64,
    },
    Photo(Photo),
    Lookup(search::Lookup),
    Around(u64, u64),
    Folder(u64, search::FolderChange),
    Open(u64),
    Older(u64),
    Read(u64),
    Send {
        room: u64,
        key: u64,
        text: String,
        parent: Option<u64>,
    },
    Vote {
        room: u64,
        id: u64,
        answers: Vec<String>,
    },
    React {
        emoji: String,
        room: u64,
        id: u64,
        remove: bool,
    },
    Edit {
        room: u64,
        id: u64,
        text: String,
    },
    Delete {
        room: u64,
        id: u64,
    },
    Join(u64),
    Recover,
    Verify,
    Logout,
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Listing {
    local: u64,
    name: String,
    preview: String,
    access: Access,
    unread: u32,
    rank: i64,
    #[serde(default)]
    avatar: Option<u64>,
    folders: Vec<String>,
    meta: search::Metadata,
}

pub enum Notice {
    Photo(PhotoTarget, Result<syna::core::Bitmap>),
    Download(PhotoTarget, usize, usize),
    Namespace(String),
    Matches(u64, search::Reply),
    Status(&'static str),
    Prompt(Prompt),
    Ready(Option<Vec<Listing>>),
    Connection(bool),
    Rooms(Vec<Listing>),
    History {
        local: u64,
        messages: Vec<Message>,
        more: bool,
    },
    Receipt {
        local: u64,
        key: u64,
        id: Option<u64>,
        state: Delivery,
    },
    Vacant,
    End(&'static str),
}

#[derive(Clone)]
struct Sink {
    session: Session,
    address: Messenger<Mail>,
}

impl Sink {
    async fn emit(&self, event: Notice) -> Result<()> {
        let mut mail = Mail::Live(self.session, Box::new(event));
        loop {
            match self.address.send(mail) {
                Ok(()) => return Ok(()),
                Err(SendError::Closed(_)) => return Err("Window closed"),
                Err(SendError::Full(returned)) => {
                    mail = returned;
                    tokio::time::sleep(Duration::from_millis(8)).await;
                }
            }
        }
    }

    async fn ask(&self, label: &'static str, hidden: bool) -> Result<Secret> {
        self.input(
            label,
            hidden,
            "Type or paste with Ctrl+V. Enter continues. Escape cancels.",
        )
        .await
    }

    async fn input(&self, label: &'static str, hidden: bool, help: &'static str) -> Result<Secret> {
        let (answer, response) = oneshot::channel();
        self.emit(Notice::Prompt(Prompt::Input(Field {
            label,
            hidden,
            help,
            answer,
            value: Secret::new(String::new()),
        })))
        .await?;
        response.await.map_err(|_| "Sign-in cancelled")
    }

    async fn choose(&self, methods: Vec<Method>) -> Result<Method> {
        let (answer, response) = oneshot::channel();
        self.emit(Notice::Prompt(Prompt::Methods { methods, answer }))
            .await?;
        response.await.map_err(|_| "Sign-in cancelled")
    }

    async fn receipt(&self, local: u64, key: u64, id: Option<u64>, state: Delivery) -> Result<()> {
        self.emit(Notice::Receipt {
            local,
            key,
            id,
            state,
        })
        .await
    }
}

struct Link {
    session: Session,
    tx: mpsc::Sender<Request>,
    cancel: Option<oneshot::Sender<()>>,
    ready: bool,
    restoring: bool,
    status: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Method {
    OAuth,
    Sso,
    Password,
}

impl Method {
    fn label(self) -> &'static str {
        match self {
            Self::OAuth => "Browser",
            Self::Sso => "Single sign-on",
            Self::Password => "Password",
        }
    }
}

pub enum Prompt {
    Input(Field),
    Methods {
        methods: Vec<Method>,
        answer: oneshot::Sender<Method>,
    },
    Scan(Arc<[syna::paint::Layer]>),
}
impl Prompt {
    fn input(&mut self) -> Option<&mut Field> {
        if let Self::Input(input) = self {
            Some(input)
        } else {
            None
        }
    }
    fn closed(&self) -> bool {
        match self {
            Self::Input(field) => field.answer.is_closed(),
            Self::Methods { answer, .. } => answer.is_closed(),
            Self::Scan(_) => false,
        }
    }
}

pub struct Field {
    help: &'static str,
    label: &'static str,
    hidden: bool,
    answer: oneshot::Sender<Secret>,
    value: Secret,
}

pub struct Live {
    runtime: tokio::runtime::Runtime,
    links: BTreeMap<AccountId, Link>,
    prompts: BTreeMap<AccountId, Prompt>,
    status: BTreeMap<AccountId, &'static str>,
    pub open: bool,
    slot: usize,
    attempt: u64,
    next_row: u64,
    ranks: BTreeMap<u64, i64>,
    avatars: avatars::Avatars,
    pub more: BTreeMap<Conversation, bool>,
    panel: panel::Panel,
    telegram_setup: Option<&'static str>,
    pub editing: Option<(Conversation, u64, String)>,
}

const ACCOUNTS: [AccountId; 4] = [
    AccountId {
        adapter: "telegram",
        local: 1,
    },
    AccountId {
        adapter: "matrix",
        local: 1,
    },
    AccountId {
        adapter: "telegram",
        local: 2,
    },
    AccountId {
        adapter: "matrix",
        local: 2,
    },
];

fn identity(account: AccountId) -> model::Identity {
    let (label, badge, tint) = match (account.adapter, account.local) {
        ("telegram", 1) => ("Telegram · 1", "T1", "#2870cf"),
        ("telegram", _) => ("Telegram · 2", "T2", "#4966a9"),
        ("matrix", 1) => ("Matrix · 1", "M1", "#087863"),
        _ => ("Matrix · 2", "M2", "#8950b5"),
    };
    model::Identity { label, badge, tint }
}

impl Inbox {
    pub fn restore_accounts(&mut self, address: &Messenger<Mail>) {
        let Some(live) = &mut self.live else { return };
        if !live.links.is_empty() || live.attempt != 0 {
            return;
        }
        live.open = false;
        for account in ACCOUNTS {
            let session = live.start(account, address.clone(), telegram::Login::Restore);
            self.accounts.store.attach(session);
        }
        self.dirty = true;
    }
}

impl Live {
    pub fn new(ui: &mut Ui, root: Container) -> std::result::Result<Self, String> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_stack_size(8 * 1024 * 1024)
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            runtime,
            links: BTreeMap::new(),
            prompts: BTreeMap::new(),
            status: BTreeMap::new(),
            open: true,
            slot: 0,
            attempt: 0,
            next_row: 0,
            ranks: BTreeMap::new(),
            avatars: Default::default(),
            more: BTreeMap::new(),
            panel: panel::Panel::new(ui, root)?,
            telegram_setup: telegram::credentials().err(),
            editing: None,
        })
    }

    pub fn restoring(&self) -> bool {
        self.links.values().any(|link| link.restoring)
    }

    fn start(
        &mut self,
        account: AccountId,
        address: Messenger<Mail>,
        method: telegram::Login,
    ) -> Session {
        let restoring = matches!(method, telegram::Login::Restore);
        self.status.remove(&account);
        self.attempt += 1;
        let session = Session {
            account,
            generation: self.attempt,
        };
        let (tx, rx) = mpsc::channel(32);
        let (cancel, stop) = oneshot::channel();
        self.links.insert(
            account,
            Link {
                session,
                tx,
                ready: false,
                restoring,
                status: if restoring {
                    "Restoring session…"
                } else {
                    "Starting…"
                },
                cancel: Some(cancel),
            },
        );
        let sink = Sink { session, address };
        self.runtime.spawn(async move {
            let run = async {
                let Some(vault) = vault::Vault::open(account, restoring).await? else {
                    return Ok(Notice::Vacant);
                };
                sink.emit(Notice::Namespace(vault.namespace())).await?;
                match account.adapter {
                    "telegram" => telegram::run(&sink, vault, method, rx).await?,
                    _ => matrix::run(&sink, vault, rx).await?,
                }
                Ok(Notice::End("Signed out"))
            };
            let result = tokio::select! {
                biased;
                _ = stop => Notice::End("Disconnected"),
                result = run => result.unwrap_or_else(Notice::End),
            };
            let _ = sink.emit(result).await;
        });
        session
    }

    fn accepts(&self, session: Session) -> bool {
        self.links
            .get(&session.account)
            .is_some_and(|link| link.session == session)
    }

    // Background previews must never open the account panel or take the
    // last queue slot away from an explicit user command.
    pub fn preview(&self, session: Session, photo: Photo) -> bool {
        self.links.get(&session.account).is_some_and(|link| {
            link.ready
                && link.session == session
                && link.cancel.is_some()
                && link.tx.capacity() > 1
                && link.tx.try_send(Request::Photo(photo)).is_ok()
        })
    }

    pub fn command(&mut self, session: Session, command: Request) -> bool {
        let Some(link) = self.links.get_mut(&session.account) else {
            return false;
        };
        if !link.ready || link.cancel.is_none() || link.session != session {
            return false;
        }
        if link.tx.try_send(command).is_err() {
            link.status = "Account busy. Try again.";
            self.open = true;
            return false;
        }
        true
    }

    // The same capability controls both the disclosure shown to the user
    // and whether the adapter can receive any part of the query string.
    pub fn search_source(
        &self,
        session: Session,
        scope: search::Scope,
    ) -> Option<(&'static str, bool)> {
        use search::Scope::*;
        if !self
            .links
            .get(&session.account)
            .is_some_and(|link| link.ready && link.session == session && link.cancel.is_some())
        {
            return None;
        }
        match (session.account.adapter, scope) {
            ("telegram", All | Messages | History | Chats | Contacts | Stickers) => {
                Some(("Send search words to Telegram", true))
            }
            ("telegram", Folders) => Some(("Show this account’s native folders", false)),
            ("telegram", Members | Admins | Banned | Blocked | Gifs) => {
                Some(("Fetch list · filter on this device", false))
            }
            ("matrix", All | Contacts) => {
                Some(("Send search words to the Matrix user directory", true))
            }
            ("matrix", Members | Admins | Banned) => {
                Some(("Fetch members · filter on this device", false))
            }
            ("matrix", Blocked) => Some(("Read local ignored users", false)),
            _ => None,
        }
    }

    pub fn rank(&self, row: u64) -> i64 {
        self.ranks.get(&row).copied().unwrap_or_default()
    }
    pub fn shutdown(&mut self) {
        self.prompts.clear();
        for link in self.links.values_mut() {
            if let Some(cancel) = link.cancel.take() {
                let _ = cancel.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests;

/// Build only links with an unambiguous native destination. Never turn a
/// user dialog into a public Telegram post link.
pub(crate) fn message_link(
    session: domain::Session,
    meta: &search::Metadata,
    message: &Message,
) -> Option<String> {
    match session.account.adapter {
        "telegram"
            if meta
                .flags
                .split_whitespace()
                .any(|f| matches!(f, "channel" | "group")) =>
        {
            let username = meta.handle.split_whitespace().next()?.strip_prefix('@')?;
            if !username
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return None;
            }
            let id = message.native.parse::<u64>().ok()?;
            Some(format!("https://t.me/{username}/{id}"))
        }
        "matrix" => {
            use matrix_sdk::ruma::{EventId, RoomId};
            let room = RoomId::parse(&meta.native).ok()?;
            let event = EventId::parse(&message.native).ok()?;
            Some(room.matrix_to_event_uri(event).to_string())
        }
        _ => None,
    }
}
