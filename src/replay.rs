//! Deterministic transport faults. The oracle folds the contiguous prefix of
//! each source log from scratch without looking at the store's pending map.
use crate::{
    domain::*,
    fixtures::{self, room},
};
use std::collections::BTreeMap;
use syna::messaging::{Handler, Looper, SendError};

#[derive(Debug, Clone)]
enum Event {
    Attach(Session),
    Remove(Session),
    Deliver(Box<Packet>),
}

#[derive(Default)]
struct Trace {
    store: Store,
    log: Vec<Event>,
    error: Option<String>,
    retries: usize,
}

impl Trace {
    fn record(&mut self, event: Event) {
        if self.error.is_some() {
            return;
        }
        match &event {
            Event::Attach(id) => self.store.attach(*id),
            Event::Remove(id) => {
                self.store.streams.remove(id);
            }
            Event::Deliver(packet) => {
                self.store.receive((**packet).clone());
            }
        }
        self.log.push(event);
        let mut sources = BTreeMap::new();
        for entry in &self.log {
            match entry {
                Event::Attach(id) => {
                    sources.retain(|session: &Session, _| session.account != id.account);
                    sources.insert(*id, BTreeMap::new());
                }
                Event::Remove(id) => {
                    sources.remove(id);
                }
                Event::Deliver(p) => {
                    if let Some(history) = sources.get_mut(&p.target.session) {
                        history.entry(p.seq).or_insert(p);
                    }
                }
            }
        }
        let mut consistent = self.store.streams.len() == sources.len();
        for (id, history) in sources {
            let mut reference = Account::default();
            let mut applied = 0;
            for (seq, p) in history {
                if seq != applied + 1 {
                    break;
                }
                reference.apply(p.target.local, p.change.clone());
                applied += 1;
            }
            consistent &= self
                .store
                .streams
                .get(&id)
                .is_some_and(|stream| stream.applied == applied && stream.account == reference);
        }
        if !consistent {
            self.error = Some(self.failure("first divergence"));
        }
    }

    fn deliver(&mut self, packets: Vec<Packet>) {
        let mut inbox = Looper::new(2, || {});
        let address = inbox.messenger();
        for mut packet in packets {
            loop {
                match address.send(packet) {
                    Ok(()) => break,
                    Err(SendError::Full(returned)) => {
                        self.retries += 1;
                        inbox.dispatch(1, self, &mut ());
                        packet = returned;
                    }
                    Err(SendError::Closed(_)) => unreachable!("local replay inbox"),
                }
            }
        }
        while inbox.pending() {
            inbox.dispatch(1, self, &mut ());
        }
    }

    fn failure(&self, reason: &str) -> String {
        // Only fixture coordinates belong in the diagnostic, never message bodies.
        let steps: Vec<_> = self
            .log
            .iter()
            .map(|event| match event {
                Event::Attach(id) => format!("attach {id:?}"),
                Event::Remove(id) => format!("remove {id:?}"),
                Event::Deliver(packet) => format!("deliver {:?} seq={}", packet.target, packet.seq),
            })
            .collect();
        format!("{reason} at event {}\n{}", steps.len(), steps.join("\n"))
    }

    fn check(&self, ok: bool, reason: &str) -> Result<(), String> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        if ok {
            Ok(())
        } else {
            Err(self.failure(reason))
        }
    }
}
impl Handler<Packet> for Trace {
    fn handle(&mut self, packet: Packet, _: &mut ()) {
        self.record(Event::Deliver(Box::new(packet)))
    }
}

fn shuffle(packets: &mut [Packet], mut seed: u64) {
    for i in (1..packets.len()).rev() {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        packets.swap(i, ((seed >> 32) as usize) % (i + 1));
    }
}

pub fn mixed(seed: u64) -> Result<String, String> {
    let mut trace = Trace::default();
    let mut tg = fixtures::telegram(Session {
        account: AccountId {
            adapter: "telegram",
            local: 1,
        },
        generation: 1,
    });
    let mut mx = fixtures::matrix(Session {
        account: AccountId {
            adapter: "matrix",
            local: 1,
        },
        generation: 1,
    });
    let t = Conversation {
        session: tg.session(),
        local: 1,
    };
    let m = Conversation {
        session: mx.session(),
        local: 1,
    };
    for source in [&mut tg, &mut mx] {
        trace.record(Event::Attach(source.session()));
        let challenge = source.challenge();
        trace.deliver(vec![source.status(challenge)]);
    }
    trace.check(
        trace.store.streams[&m.session].account.connection
            != trace.store.streams[&t.session].account.connection,
        "login flows crossed",
    )?;
    let mut invite = room("Library", "", 0);
    invite.access = Access::Invited;
    let mut channel = room("News", "Announcement", 0);
    channel.access = Access::ReadOnly;
    // Hold Matrix login until Telegram has processed its whole batch.
    let delayed_login = mx.status(Connection::Online);
    let mut batch = vec![
        tg.status(Connection::Online),
        tg.emit(1, Change::Open(room("Field notes", "Telegram", 0))),
        mx.emit(1, Change::Open(room("Field notes", "Matrix", 0))),
        tg.emit(2, Change::Open(channel)),
        mx.emit(2, Change::Open(invite)),
        mx.emit(1, Change::RequestPage(1)),
        mx.emit(1, Change::RequestPage(2)),
        mx.emit(
            1,
            Change::Page {
                generation: 1,
                messages: vec![Message::text(2, "obsolete")],
            },
        ),
        mx.emit(
            1,
            Change::Message(Message {
                body: Body::Encrypted,
                ..Message::text(11, "")
            }),
        ),
        mx.emit(
            1,
            Change::Message(Message {
                revision: 2,
                body: Body::Redacted,
                ..Message::text(11, "")
            }),
        ),
        mx.emit(
            1,
            Change::Page {
                generation: 2,
                messages: vec![Message::text(1, "history"), Message::text(11, "stale copy")],
            },
        ),
        tg.emit(
            1,
            Change::Message(Message {
                body: Body::Unsupported,
                ..Message::text(11, "")
            }),
        ),
    ];
    batch.extend_from_within(2..7);
    shuffle(&mut batch, seed);
    trace.deliver(batch);
    trace.check(
        trace
            .store
            .room(t)
            .is_some_and(|r| r.preview() == "Unsupported message")
            && trace.store.room(m).is_none(),
        "blocked session stalled another account",
    )?;
    trace.deliver(vec![delayed_login]);
    trace.check(trace.store.room(m).is_some(), "missing Matrix room")?;
    let matrix = trace.store.room(m).unwrap();
    trace.check(
        matrix.messages.contains_key(&1)
            && !matrix.messages.contains_key(&2)
            && matrix.messages[&11].body == Body::Redacted,
        "history resurrected stale content",
    )?;
    let reply = Reply {
        target: t,
        parent: Some(10),
        text: "See you there".into(),
    };
    let selected = Reply {
        target: m,
        ..reply.clone()
    };
    trace.check(
        trace.store.dispatch(mx.as_mut(), reply.clone()) == Err(Refusal::Expired),
        "wrong destination accepted",
    )?;
    for (source, target) in [(&mut tg, t), (&mut mx, m)] {
        let blocked = Reply {
            target: Conversation { local: 2, ..target },
            ..reply.clone()
        };
        trace.check(
            trace.store.dispatch(source.as_mut(), blocked) == Err(Refusal::Forbidden),
            "read-only send",
        )?;
    }
    trace.deliver(vec![
        tg.emit(1, Change::Access(Access::ReadOnly)),
        mx.status(Connection::Offline),
    ]);
    trace.check(
        trace.store.dispatch(tg.as_mut(), reply.clone()) == Err(Refusal::Forbidden),
        "permission not rechecked",
    )?;
    trace.check(
        trace.store.dispatch(mx.as_mut(), selected.clone()) == Err(Refusal::Offline),
        "offline send",
    )?;
    trace.deliver(vec![tg.emit(1, Change::Access(Access::Member))]);
    let ack = trace
        .store
        .dispatch(tg.as_mut(), reply.clone())
        .map_err(|e| trace.failure(&format!("dispatch failed {e:?}")))?;
    trace.deliver(vec![ack.clone(), ack]);
    trace.check(
        trace.store.room(t).is_some_and(|room| {
            room.unread == 1
                && room
                    .messages
                    .values()
                    .filter(|msg| msg.reply_to == Some(10) && msg.thread_root == Some(10))
                    .count()
                    == 1
        }),
        "duplicate or missing threaded reply",
    )?;
    trace.record(Event::Remove(t.session));
    trace.deliver(vec![mx.status(Connection::Online)]);
    let ack = trace
        .store
        .dispatch(mx.as_mut(), selected)
        .map_err(|e| trace.failure(&format!("dispatch failed {e:?}")))?;
    trace.deliver(vec![ack]);
    trace.check(
        trace
            .store
            .room(m)
            .is_some_and(|r| r.preview() == "See you there"),
        "second session stopped",
    )?;
    let next = Session {
        generation: 2,
        ..t.session
    };
    trace.record(Event::Attach(next));
    trace.deliver(vec![tg.incoming(1)]);
    trace.check(
        trace.store.room(t).is_none() && trace.store.streams[&next].account.rooms.is_empty(),
        "late delivery survived logout",
    )?;
    let mut replacement = fixtures::telegram(next);
    trace.deliver(vec![
        replacement.status(Connection::Online),
        replacement.emit(1, Change::Open(room("Field notes", "New session", 0))),
    ]);
    trace.record(Event::Remove(m.session));
    trace.check(
        trace.store.dispatch(replacement.as_mut(), reply) == Err(Refusal::Expired),
        "old command reached replacement",
    )?;
    trace.check(
        trace
            .store
            .room(Conversation { session: next, ..t })
            .is_some_and(|r| r.preview() == "New session"),
        "surviving adapter lost state",
    )?;
    let target = Conversation { session: next, ..t };
    let sent = trace
        .store
        .dispatch(
            replacement.as_mut(),
            Reply {
                target,
                parent: Some(10),
                text: "Still here".into(),
            },
        )
        .map_err(|e| trace.failure(&format!("dispatch failed {e:?}")))?;
    trace.deliver(vec![sent]);
    trace.check(
        trace
            .store
            .room(target)
            .is_some_and(|r| r.preview() == "Still here"),
        "Telegram send failed after Matrix removal",
    )?;
    Ok(format!(
        "mixed-inbox seed={seed} events={} queue_retries={} first_divergence=none",
        trace.log.len(),
        trace.retries
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeded_delivery_survives_backpressure_and_matches_reduction() {
        for seed in (0..64).chain([u64::MAX]) {
            let result = mixed(seed).unwrap_or_else(|e| panic!("seed {seed} {e}"));
            assert!(result.contains("first_divergence=none"));
            assert!(!result.contains("queue_retries=0"));
        }
    }

    #[test]
    fn divergence_stops_at_first_bad_event_and_omits_content() {
        let mut trace = Trace::default();
        let id = Session {
            account: AccountId {
                adapter: "matrix",
                local: 1,
            },
            generation: 1,
        };
        trace.record(Event::Attach(id));
        trace.store.streams.get_mut(&id).unwrap().account.connection = Some(Connection::Online);
        let mut source = fixtures::matrix(id);
        trace.deliver(vec![
            source.emit(1, Change::Open(room("private", "secret", 0))),
            source.incoming(1),
        ]);
        let error = trace.check(true, "").unwrap_err();
        assert!(error.starts_with("first divergence at event 2"));
        assert!(error.contains("seq=1"));
        assert!(!error.contains("private") && !error.contains("secret"));
    }
}
