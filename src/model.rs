//! Inbox projections. The local widget key never doubles as a service identifier.
use crate::domain::{Connection, Conversation, Store};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Identity {
    pub label: &'static str,
    pub badge: &'static str,
    pub tint: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Chat {
    pub target: Conversation,
    pub offline: bool,
    pub key: u64,
    pub account: Identity,
    pub name: String,
    pub initials: String,
    pub color: &'static str,
    pub preview: String,
    pub draft: String,
    pub tag: String,
    pub time: String,
    pub unread: u32,
}

impl Chat {
    pub fn height(&self) -> f32 {
        crate::ROW
            + if self.tag.is_empty() { 0. } else { 10. }
            + if self.draft.is_empty() { 0. } else { 22. }
    }
    pub fn source(&self) -> String {
        let label = self.account.label;
        if self.offline {
            format!("{label} · Offline")
        } else {
            label.to_owned()
        }
    }

    pub fn refresh(&mut self, store: &Store) {
        let room = store.room(self.target).expect("registered conversation");
        self.offline =
            store.streams[&self.target.session].account.connection != Some(Connection::Online);
        self.name.clone_from(&room.name);
        self.unread = room.unread;
        self.preview = room.preview().to_owned();
    }
}
