use super::*;

fn app() -> Inbox {
    let mut app = Inbox::new().unwrap();
    app.enable_live().unwrap();
    app.draw(Duration::ZERO);
    assert!(app.chats.is_empty());
    assert!(app.state_path.is_none());
    app
}
fn attach(app: &mut Inbox, slot: usize, generation: u64) -> (Session, mpsc::Receiver<Request>) {
    let account = ACCOUNTS[slot];
    let session = Session {
        account,
        generation,
    };
    let (tx, rx) = mpsc::channel(8);
    let (cancel, _) = oneshot::channel();
    app.live.as_mut().unwrap().links.insert(
        account,
        Link {
            session,
            tx,
            ready: false,
            restoring: false,
            status: "",
            cancel: Some(cancel),
        },
    );
    app.accounts.store.attach(session);
    (session, rx)
}
fn listing(rank: i64) -> Notice {
    Notice::Rooms(vec![Listing {
        local: 7,
        name: "Same room".into(),
        preview: "Hello".into(),
        access: Access::Member,
        unread: 1,
        rank,
        avatar: None,
        folders: vec!["People".into()],
        meta: search::Metadata::default(),
    }])
}
fn history(ids: &[u64]) -> Notice {
    Notice::History {
        local: 7,
        messages: ids.iter().map(|&id| Message::text(id, "test")).collect(),
        more: true,
    }
}

#[test]
fn masked_challenge_cannot_resume_after_cancel_or_slot_reuse() {
    let mut app = app();
    let (session, _rx) = attach(&mut app, 0, 1);
    let (answer, mut response) = oneshot::channel();
    app.notice(
        session,
        Notice::Prompt(Prompt::Input(Field {
            help: "Help",
            value: Secret::new(String::new()),
            label: "Code",
            hidden: true,
            answer,
        })),
    );
    app.live
        .as_mut()
        .unwrap()
        .prompts
        .get_mut(&session.account)
        .and_then(Prompt::input)
        .unwrap()
        .value
        .push_str("123456");
    app.draw(Duration::ZERO);
    let field = app
        .live
        .as_ref()
        .unwrap()
        .panel
        .screen
        .part("value")
        .unwrap();
    assert_eq!(
        app.ui.world.resolve(field, Label::TEXT).unwrap().value,
        "••••••│"
    );
    app.panel_action("cancel");
    assert!(matches!(
        response.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    ));
    app.notice(session, Notice::Ready(None));
    assert!(!app.live.as_ref().unwrap().links[&session.account].ready);
    app.notice(session, Notice::End("Cancelled"));
    let (new, _) = attach(&mut app, 0, 2);
    app.notice(session, listing(999));
    app.notice(session, Notice::End("Revoked"));
    assert!(app.chats.is_empty());
    assert!(app.live.as_ref().unwrap().accepts(new));
}

#[test]
fn simultaneous_accounts_keep_distinct_history_receipts_and_drafts() {
    let mut app = app();
    let (tg, mut tgrx) = attach(&mut app, 0, 1);
    let (mx, mut mxrx) = attach(&mut app, 1, 2);
    for (session, rank) in [(tg, 100), (mx, 200)] {
        app.notice(session, Notice::Ready(None));
        app.notice(session, listing(rank));
    }
    let left = Conversation {
        session: tg,
        local: 7,
    };
    let right = Conversation {
        session: mx,
        local: 7,
    };
    let t = app.accounts.rows[&left];
    let m = app.accounts.rows[&right];
    assert_ne!(t, m);
    app.draw(Duration::ZERO);
    assert_eq!(app.list.key_at([1., 1.]), Some(m));
    app.open(t);
    assert!(matches!(tgrx.try_recv(), Ok(Request::Open(7))));
    app.notice(tg, history(&[29, 52]));
    app.flow.rooms.get_mut(&left).unwrap().draft = "Keep this".into();
    app.sync_card(left);
    app.open(m);
    assert!(matches!(mxrx.try_recv(), Ok(Request::Open(7))));
    app.notice(mx, history(&[2, 1]));
    app.load_older();
    assert!(matches!(mxrx.try_recv(), Ok(Request::Older(7))));
    app.notice(mx, history(&[3, 2, 1]));
    assert_eq!(
        app.accounts
            .store
            .room(right)
            .unwrap()
            .ordered()
            .map(|m| m.id)
            .collect::<Vec<_>>(),
        [3, 2, 1]
    );
    let reading = app.flow.rooms.get_mut(&right).unwrap();
    reading.draft = "Reply".into();
    reading.reply = Some(2);
    app.submit();
    app.flush_live();
    assert!(matches!(mxrx.try_recv(), Ok(Request::Read(7))));
    let Request::Send {
        room: 7,
        key,
        parent: Some(2),
        ..
    } = mxrx.try_recv().unwrap()
    else {
        panic!()
    };
    assert!(tgrx.try_recv().is_err());
    app.notice(mx, history(&[3, 2, 1, 4]));
    app.notice(
        mx,
        Notice::Receipt {
            local: 7,
            key,
            id: Some(4),
            state: Delivery::Confirmed,
        },
    );
    let cards = app.flow.rooms[&right].project(app.accounts.store.room(right).unwrap());
    assert_eq!(cards.len(), 4);
    assert_eq!(cards[3].key, key);
    app.notice(mx, history(&[3, 2, 1]));
    assert_eq!(
        app.flow.rooms[&right]
            .project(app.accounts.store.room(right).unwrap())
            .len(),
        3
    );
    app.notice(mx, Notice::End("Revoked"));
    app.draw(Duration::ZERO);
    assert!(app.flow.active.is_none());
    assert_eq!(app.chats.len(), 1);
    assert_eq!(app.flow.rooms[&left].draft, "Keep this");
    app.open(t);
    app.draw(Duration::ZERO);
}

#[test]
fn offline_queue_and_saturated_channel_never_duplicate_a_send() {
    let mut app = app();
    let (tg, mut rx) = attach(&mut app, 0, 1);
    app.notice(tg, Notice::Ready(None));
    app.notice(tg, listing(1));
    app.open(1);
    let id = app.flow.active.unwrap();
    app.notice(tg, Notice::Connection(false));
    let state = app.flow.rooms.get_mut(&id).unwrap();
    state.draft = "Offline".into();
    state.queue().unwrap();
    app.flush_live();
    assert_eq!(app.flow.rooms[&id].sends[0].status, Delivery::Local);
    app.notice(tg, Notice::Connection(true));
    let live = app.live.as_mut().unwrap();
    while live.command(tg, Request::Read(7)) {}
    app.flush_live();
    assert_eq!(app.flow.rooms[&id].sends[0].status, Delivery::Failed);
    while rx.try_recv().is_ok() {}
    app.action();
    app.flush_live();
    app.flush_live();
    assert!(matches!(rx.try_recv(), Ok(Request::Send { .. })));
    assert!(rx.try_recv().is_err());
}

#[test]
fn qr_refresh_is_scoped_and_leaves_no_visible_code_after_cancellation() {
    let mut app = app();
    app.resize(Size {
        width: 360.,
        height: 550.,
    });
    let (session, _rx) = attach(&mut app, 0, 1);
    let send = |app: &mut Inbox, text: &str| {
        let layers = qr::layers(text).unwrap();
        app.notice(session, Notice::Prompt(Prompt::Scan(layers)));
        app.draw(Duration::ZERO);
    };
    let code = |app: &Inbox| {
        let id = app
            .live
            .as_ref()
            .unwrap()
            .panel
            .screen
            .entity(&["verification", "code"]);
        let Some(id) = id else {
            return Arc::<[syna::paint::Layer]>::default();
        };
        app.ui
            .world
            .resolve(id, PaintStyle::LAYERS)
            .unwrap()
            .value
            .clone()
    };
    send(
        &mut app,
        "tg://login?token=synthetic-local-only-1234567890abcdefghijklmnop",
    );
    let panel = &app.live.as_ref().unwrap().panel.screen;
    let qr = app
        .ui
        .accessible_bounds(panel.entity(&["verification", "code"]).unwrap())
        .unwrap();
    let cancel = app
        .ui
        .accessible_bounds(panel.part("stop").unwrap())
        .unwrap();
    assert_eq!(
        qr.size,
        Size {
            width: 180.,
            height: 180.
        }
    );
    assert!(cancel.y >= qr.y + qr.size.height);
    let first = code(&app);
    assert_eq!(first.len(), 2);
    app.panel_action("next");
    send(&mut app, "tg://login?token=rotated");
    assert_eq!(app.live.as_ref().unwrap().slot, 1);
    assert!(code(&app).is_empty());
    app.panel_action("previous");
    app.draw(Duration::ZERO);
    assert_ne!(code(&app), first);
    app.panel_action("stop");
    send(&mut app, "tg://login?token=stale");
    assert!(code(&app).is_empty());
}

#[test]
fn matrix_method_buttons_send_only_an_advertised_choice() {
    let mut app = app();
    let (session, _rx) = attach(&mut app, 1, 1);
    let (answer, mut response) = oneshot::channel();
    app.notice(
        session,
        Notice::Prompt(Prompt::Methods {
            methods: vec![Method::Sso, Method::Password],
            answer,
        }),
    );
    app.draw(Duration::ZERO);
    app.panel_action("third");
    assert!(response.try_recv().is_err());
    app.panel_action("alternate");
    assert_eq!(response.try_recv().unwrap(), Method::Password);
}

#[test]
fn first_matrix_rooms_paint_on_mailbox_wake_without_input() {
    use host::{MemoryClipboard, Viewport, Window};

    let mut app = app();
    app.panel_action("next");
    let (session, _rx) = attach(&mut app, 1, 1);
    let (wake, wakes) = std::sync::mpsc::channel();
    let mut window = Window::new(app, move || wake.send(()).unwrap());
    let mut clipboard = MemoryClipboard::default();
    let now = Duration::ZERO;
    window.event(
        Event::Viewport(Viewport {
            size: DESKTOP,
            scale: 1.,
        }),
        now,
        &mut clipboard,
    );
    window.frame(now, &mut clipboard);
    let address = window.app.address.clone().unwrap();
    let mut deliver = |event| {
        assert!(address.send(Mail::Live(session, Box::new(event))).is_ok());
        wakes.try_recv().unwrap();
        window.dispatch(now, &mut clipboard);
        assert!(window.due(now));
        window.frame(now, &mut clipboard)
    };
    deliver(Notice::Status(matrix::SYNCING));
    deliver(Notice::Connection(true));
    let rooms = (1..=22)
        .map(|local| Listing {
            local,
            name: format!("Room {local}"),
            preview: "Hello".into(),
            access: Access::Member,
            unread: 0,
            rank: local as i64,
            avatar: None,
            folders: vec![],
            meta: search::Metadata::default(),
        })
        .collect();
    let frame = deliver(Notice::Ready(Some(rooms)));
    assert!(frame.transaction.is_some());
    let app = &window.app;
    assert!(!app.live.as_ref().unwrap().open);
    assert_eq!(app.count, 22);
    assert_eq!(
        app.list.rows().count(),
        ((DESKTOP.height - HEADER) / ROW).ceil() as usize
    );
    for (index, (key, row)) in app.list.rows().enumerate() {
        let label = app.cards[&key].part("name").unwrap();
        let visible = app.ui.accessible_bounds(row).unwrap();
        assert!(visible.size.width > 0. && visible.size.height > 0.);
        // At this height only the first 12 pixels of the last row fit.
        let title = app.ui.layout.allocated_slot(label).unwrap();
        assert!(title.size.width > 0. && title.size.height > 0.);
        if title.y < DESKTOP.height {
            let bounds = app.ui.accessible_bounds(label).unwrap();
            assert!(bounds.size.width > 0. && bounds.size.height > 0.);
        }
        assert_eq!(
            app.ui.world.resolve(label, Label::TEXT).unwrap().value,
            format!("Room {}", 22 - index)
        );
    }
}

#[test]
fn matrix_first_sync_distinguishes_retries_from_an_empty_inbox() {
    let mut app = app();
    app.panel_action("next");
    let (session, _rx) = attach(&mut app, 1, 1);
    app.notice(session, Notice::Status(matrix::SYNCING));
    for (online, status) in [(false, "Reconnecting…"), (true, matrix::SYNCING)] {
        app.notice(session, Notice::Connection(online));
        app.draw(Duration::ZERO);
        let live = app.live.as_ref().unwrap();
        assert!(live.open);
        assert_eq!(live.links[&session.account].status, status);
    }
    app.notice(session, Notice::Ready(Some(vec![])));
    app.draw(Duration::ZERO);
    assert!(!app.live.as_ref().unwrap().open);
    let source = app.header.part("source").unwrap();
    assert_eq!(
        app.ui.world.resolve(source, Label::TEXT).unwrap().value,
        "No chats yet"
    );
}

#[test]
fn local_search_never_queues_network_work_and_lookup_targets_one_account() {
    let mut app = app();
    let (a, mut a_rx) = attach(&mut app, 0, 1);
    let (b, mut b_rx) = attach(&mut app, 1, 2);
    for s in [a, b] {
        app.notice(s, Notice::Ready(None));
        app.notice(s, listing(10));
    }
    let id = Conversation {
        session: a,
        local: 7,
    };
    app.open(app.accounts.rows[&id]);
    assert!(matches!(a_rx.try_recv(), Ok(Request::Open(7))));
    app.notice(a, history(&[1, 2]));
    app.find();
    app.timeline.field.set_text(&mut app.ui, "private");
    app.edited();
    app.done();
    app.show_search(search::Scope::All);
    app.draw(Duration::ZERO);
    assert!(a_rx.try_recv().is_err() && b_rx.try_recv().is_err());
    app.lookup(a);
    assert!(matches!(a_rx.try_recv(), Ok(Request::Lookup(_))));
    assert!(b_rx.try_recv().is_err());
}

#[test]
fn explicit_member_lookup_omits_search_text_and_outlives_other_logout() {
    let mut app = app();
    let (a, _a_rx) = attach(&mut app, 0, 1);
    let (b, mut b_rx) = attach(&mut app, 1, 2);
    for s in [a, b] {
        app.notice(s, Notice::Ready(None));
        app.notice(s, listing(10));
    }
    let id = Conversation {
        session: b,
        local: 7,
    };
    app.open(app.accounts.rows[&id]);
    assert!(matches!(b_rx.try_recv(), Ok(Request::Open(7))));
    app.show_search(search::Scope::Banned);
    app.draw(Duration::ZERO);
    let mut window = host::Window::new(app, || {});
    let mut clipboard = host::MemoryClipboard::default();
    window.event(
        Event::Viewport(host::Viewport {
            size: DESKTOP,
            scale: 1.,
        }),
        Duration::ZERO,
        &mut clipboard,
    );
    window.frame(Duration::ZERO, &mut clipboard);
    window.event(
        Event::Commit("private".into()),
        Duration::ZERO,
        &mut clipboard,
    );
    let app = &mut window.app;
    assert_eq!(app.search_field().unwrap().editor().text(), "private");
    assert!(b_rx.try_recv().is_err());
    app.lookup(b);
    let Request::Lookup(request) = b_rx.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(request.room, Some(7));
    assert!(request.text.is_empty());
    assert!(
        app.live
            .as_ref()
            .unwrap()
            .search_source(b, search::Scope::History)
            .is_none()
    );
    app.notice(a, Notice::End("Revoked"));
    app.draw(Duration::ZERO);
    assert_eq!(app.search_field().unwrap().editor().text(), "private");
}

#[test]
fn same_name_folders_edit_only_the_selected_native_account() {
    let mut app = app();
    let (a, mut a_rx) = attach(&mut app, 0, 1);
    let (b, mut b_rx) = attach(&mut app, 2, 2);
    for s in [a, b] {
        app.notice(s, Notice::Ready(None));
    }
    app.show_search(search::Scope::Folders);
    for (s, rx) in [(a, &mut a_rx), (b, &mut b_rx)] {
        app.lookup(s);
        let Request::Lookup(query) = rx.try_recv().unwrap() else {
            panic!()
        };
        let target = search::Target::Folder(s, 7, "Weekend".into());
        let hit = search::Hit::new(target, "Weekend", "Telegram folder");
        app.notice(
            s,
            Notice::Matches(
                query.generation,
                Ok(search::Page {
                    hits: vec![hit],
                    next: String::new(),
                }),
            ),
        );
    }
    let mut window = host::Window::new(app, || {});
    let mut clipboard = host::MemoryClipboard::default();
    let mut event = |event| {
        window.event(event, Duration::ZERO, &mut clipboard);
        window.frame(Duration::ZERO, &mut clipboard);
    };
    event(Event::Viewport(host::Viewport {
        size: DESKTOP,
        scale: 1.,
    }));
    let press = |key, control| Event::Key {
        key,
        text: None,
        pressed: true,
        modifiers: Modifiers {
            control,
            ..Default::default()
        },
        repeat: false,
    };
    event(press(Key::Named(NamedKey::ArrowDown), false));
    event(press(Key::Character("p".into()), true));
    event(press(Key::Named(NamedKey::Enter), false));
    event(press(Key::Character("l".into()), true));
    event(Event::Commit("Trips".into()));
    event(press(Key::Named(NamedKey::Enter), false));
    assert!(a_rx.try_recv().is_err());
    assert!(
        matches!(b_rx.try_recv(),Ok(Request::Folder(_,search::FolderChange::Rename(7,name))) if name=="Trips")
    );
}

#[test]
fn first_viewport_checks_every_slot_then_opens_accounts_for_an_empty_keyring() {
    let (wake, wakes) = std::sync::mpsc::channel();
    let mut window = host::Window::new(app(), move || {
        let _ = wake.send(());
    });
    let mut clipboard = host::MemoryClipboard::default();
    let now = Duration::ZERO;
    window.event(
        Event::Viewport(host::Viewport {
            size: DESKTOP,
            scale: 1.,
        }),
        now,
        &mut clipboard,
    );
    let live = window.app.live.as_ref().unwrap();
    assert!(!live.open);
    for id in ACCOUNTS {
        assert!(live.links[&id].restoring);
    }
    while window.app.live.as_ref().unwrap().restoring() {
        wakes.recv_timeout(Duration::from_secs(5)).unwrap();
        window.dispatch(now, &mut clipboard);
    }
    let live = window.app.live.as_ref().unwrap();
    assert!(live.open && live.status.is_empty() && live.links.is_empty());
    assert!(window.app.accounts.store.streams.is_empty());
}

#[test]
fn startup_keeps_the_inbox_visible_regardless_of_slot_completion_order() {
    for failures_first in [true, false] {
        let mut app = app();
        let sessions = [0, 1, 2, 3].map(|i| attach(&mut app, i, i as u64 + 1).0);
        let live = app.live.as_mut().unwrap();
        live.open = false;
        for link in live.links.values_mut() {
            link.restoring = true;
        }
        let [empty, matrix, telegram, expired] = sessions;
        for failures in [failures_first, !failures_first] {
            if failures {
                app.notice(expired, Notice::End("Matrix session revoked"));
                app.notice(empty, Notice::Vacant);
            } else {
                for session in [matrix, telegram] {
                    app.notice(session, Notice::Ready(None));
                    app.notice(session, listing(1));
                }
            }
            assert!(!app.live.as_ref().unwrap().open);
        }
        app.draw(Duration::ZERO);
        assert_eq!(app.count, 2);
        app.notice(telegram, Notice::End("Signed out"));
        assert!(!app.live.as_ref().unwrap().open);
        app.notice(matrix, Notice::End("Matrix session revoked"));
        assert!(app.live.as_ref().unwrap().open);
    }
}

#[test]
fn gallery_cancel_and_slot_replacement_drop_late_pixels() {
    let mut app = app();
    let (session, mut rx) = attach(&mut app, 0, 1);
    app.notice(session, Notice::Ready(None));
    app.notice(session, listing(1));
    app.open(1);
    let mut msg = Message::text(12, "Photo");
    msg.media = "photo".into();
    app.notice(
        session,
        Notice::History {
            local: 7,
            messages: vec![msg],
            more: false,
        },
    );
    let target = app.flow.active.unwrap();
    app.show_photo(target, 12);
    let mut task = loop {
        if let Request::Photo(photo) = rx.try_recv().unwrap() {
            break photo;
        }
    };
    assert_eq!(task.id, 12);
    app.notice(session, Notice::Download(task.generation, 3, 6));
    assert!(app.gallery.status.contains("50%"));
    app.close_thread();
    assert!(matches!(
        task.cancel.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    ));
    app.notice(
        session,
        Notice::Photo(
            task.generation,
            Ok(app.timeline.photo.bitmap(&app.ui.world).unwrap().clone()),
        ),
    );
    assert!(app.gallery.pixels.is_none());
}

#[test]
fn same_id_edits_hide_new_spoilers_and_invalidate_old_album_pixels() {
    use crate::rich::{Action, Mark, Rich, Span};
    let mut app = app();
    let (session, _rx) = attach(&mut app, 0, 1);
    app.notice(session, Notice::Ready(None));
    app.notice(session, listing(1));
    app.open(1);
    let history = |caption: &str| {
        let mut msg = Message::text(12, "");
        msg.body = Rich::body(
            caption.into(),
            vec![Span {
                range: 0..caption.len(),
                mark: Mark::Spoiler,
            }],
        );
        msg.media = "photo".into();
        msg.album = 5;
        Notice::History {
            local: 7,
            messages: vec![msg],
            more: false,
        }
    };
    app.notice(session, history("old"));
    let target = app.flow.active.unwrap();
    app.card_action(Action::Reveal);
    assert!(!app.flow.rooms[&target].revealed.is_empty());
    app.show_photo(target, 12);
    let generation = PhotoTarget::Viewer(app.gallery.generation);
    let photo = app.timeline.photo.bitmap(&app.ui.world).unwrap().clone();
    app.notice(session, Notice::Photo(generation, Ok(photo.clone())));
    assert!(app.timeline.previews.images.contains_key(&12));
    app.notice(session, history("new"));
    assert!(app.gallery.current.is_none());
    assert!(app.timeline.previews.images.is_empty());
    assert!(app.flow.rooms[&target].revealed.is_empty());
    app.notice(session, Notice::Photo(generation, Ok(photo)));
    assert!(app.gallery.pixels.is_none());
}

#[test]
fn poll_closing_during_vote_and_failed_reaction_keep_server_state() {
    use crate::rich::{Action, Choice, Poll};
    let mut app = app();
    let (session, mut rx) = attach(&mut app, 0, 1);
    app.notice(session, Notice::Ready(None));
    app.notice(session, listing(1));
    app.open(1);
    let history = |closed: bool| {
        let mut msg = Message::text(42, "");
        msg.body = domain::Body::Poll(Box::new(Poll {
            question: "When?".into(),
            choices: ["Today", "Tomorrow"]
                .into_iter()
                .map(|name| Choice {
                    id: name.into(),
                    text: name.into(),
                    chosen: false,
                    votes: closed.then_some(3),
                })
                .collect(),
            limit: 1,
            closed,
        }));
        Notice::History {
            local: 7,
            messages: vec![msg],
            more: false,
        }
    };
    app.notice(session, history(false));
    while rx.try_recv().is_ok() {}
    app.card_action(Action::Vote(1));
    assert!(
        matches!(rx.try_recv(),Ok(Request::Vote{room:7,id:42,answers}) if answers == ["Tomorrow"])
    );
    app.notice(session, history(true));
    app.notice(session, Notice::Status("Vote rejected"));
    app.card_action(Action::Vote(0));
    assert!(rx.try_recv().is_err());
    let card = &app.timeline.items[0];
    assert!(card.body.contains("Poll closed"));
    assert!(!card.body.contains('●'));
    app.card_action(Action::React("👍".into()));
    assert!(matches!(
        rx.try_recv(),
        Ok(Request::React {
            room: 7,
            id: 42,
            remove: false, emoji
        }) if emoji == "👍"
    ));
    app.notice(session, Notice::Status("Reaction failed"));
    assert!(!app.timeline.items[0].body.contains("👍"));
}

fn inline_batch(count: u64, changed: u64) -> Notice {
    Notice::History {
        local: 7,
        more: false,
        messages: (1..=count)
            .map(|id| {
                let mut m = Message::text(id, format!("Caption {id}"));
                m.media = "photo".into();
                m.album = -123;
                m.media_id = if id == 1 { changed } else { id };
                m
            })
            .collect(),
    }
}

fn requests(rx: &mut mpsc::Receiver<Request>) -> Vec<Photo> {
    let mut tasks = Vec::new();
    while let Ok(request) = rx.try_recv() {
        if let Request::Photo(photo) = request {
            tasks.push(photo);
        }
    }
    tasks
}

#[test]
fn visible_album_loads_without_opening_and_rejects_replaced_media() {
    let mut app = app();
    let (session, mut rx) = attach(&mut app, 0, 1);
    app.notice(session, Notice::Ready(None));
    app.notice(session, listing(1));
    app.open(1);
    app.notice(session, inline_batch(2, 1));
    app.draw(Duration::ZERO);
    let mut tasks = requests(&mut rx);
    assert_eq!(tasks.iter().map(|p| p.id).collect::<Vec<_>>(), [1, 2]);
    assert!(app.gallery.current.is_none());
    let offset = app.timeline.list.offset();
    let second = app.timeline.route.clone();
    app.notice(
        session,
        Notice::Photo(tasks[1].generation, Ok(second.clone())),
    );
    app.draw(Duration::ZERO);
    assert_eq!(app.timeline.list.offset(), offset);
    assert!(requests(&mut rx).is_empty());
    let image = |app: &Inbox, key: &str| {
        let slot = app.timeline.cards[&2].pixels(key).unwrap();
        app.ui
            .world
            .resolve(slot, PaintStyle::BITMAP)
            .map(|p| p.value)
    };
    assert!(image(&app, "1").is_none());
    assert_eq!(image(&app, "2").unwrap().pixels, second.pixels);
    app.notice(session, inline_batch(2, 99));
    assert!(
        tasks[0]
            .cancel
            .try_recv()
            .is_err_and(|e| e == oneshot::error::TryRecvError::Closed)
    );
    app.draw(Duration::ZERO);
    let next = requests(&mut rx);
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].id, 1);
    app.notice(
        session,
        Notice::Photo(tasks[0].generation, Ok(second.clone())),
    );
    app.draw(Duration::ZERO);
    assert!(image(&app, "1").is_none());
    let first = app.timeline.photo.bitmap(&app.ui.world).unwrap().clone();
    app.notice(
        session,
        Notice::Photo(next[0].generation, Ok(first.clone())),
    );
    app.draw(Duration::ZERO);
    assert_eq!(image(&app, "1").unwrap().pixels, first.pixels);
    assert_eq!(image(&app, "2").unwrap().pixels, second.pixels);
    assert!(app.gallery.current.is_none());
    app.notice(session, inline_batch(2, 100));
    app.draw(Duration::ZERO);
    assert!(image(&app, "1").is_none());
    assert!(image(&app, "2").is_some());
}

#[test]
fn inline_downloads_are_bounded_and_cancelled_when_scrolled_out() {
    let mut app = app();
    let (session, mut rx) = attach(&mut app, 0, 1);
    app.notice(session, Notice::Ready(None));
    app.notice(session, listing(1));
    app.open(1);
    app.notice(session, inline_batch(6, 1));
    app.draw(Duration::ZERO);
    let mut initial = requests(&mut rx);
    assert_eq!(initial.len(), 3);
    app.notice(
        session,
        Notice::Photo(initial[0].generation, Err(photo::MISSING)),
    );
    app.draw(Duration::ZERO);
    let mut next = requests(&mut rx);
    assert_eq!(next.len(), 1);
    assert!(next[0].id > 3);
    assert!(app.timeline.previews.failed.contains_key(&initial[0].id));
    let Notice::History { mut messages, .. } = inline_batch(6, 1) else {
        unreachable!()
    };
    messages.extend((7..40).map(|id| Message::text(id, "Text")));
    app.notice(
        session,
        Notice::History {
            local: 7,
            messages,
            more: false,
        },
    );
    app.timeline.list.apply(ListAction::Last);
    app.draw(Duration::ZERO);
    for task in initial[1..].iter_mut().chain(&mut next) {
        assert!(matches!(
            task.cancel.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
    }
    assert!(app.timeline.previews.failed.is_empty());
    app.timeline.list.apply(ListAction::First);
    app.draw(Duration::ZERO);
    let mut retry = requests(&mut rx);
    assert_eq!(retry.len(), 3);
    app.close_thread();
    assert!(matches!(
        retry[0].cancel.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    ));
    app.notice(
        session,
        Notice::Photo(retry[0].generation, Ok(app.timeline.route.clone())),
    );
    assert!(app.timeline.previews.images.is_empty());
}

#[test]
fn album_growth_and_deletion_keep_the_reader_on_the_same_photo() {
    let mut app = app();
    let (session, _rx) = attach(&mut app, 0, 1);
    app.notice(session, Notice::Ready(None));
    app.notice(session, listing(1));
    app.open(1);
    let history = |count| {
        let Notice::History { mut messages, .. } = inline_batch(count, 1) else {
            unreachable!()
        };
        messages.extend((8..30).map(|id| Message::text(id, "Text")));
        Notice::History {
            local: 7,
            messages,
            more: false,
        }
    };
    app.notice(session, history(2));
    app.timeline.select_message(1);
    app.timeline.list.apply(ListAction::Scroll(19.25));
    let anchor = app.timeline.list.row_top(2).unwrap();
    for count in [3, 2, 1] {
        app.notice(session, history(count));
        assert_eq!(app.timeline.list.row_top(count), Some(anchor));
        assert_eq!(app.timeline.selected_message(), Some(1));
    }
}

#[test]
fn visible_avatars_follow_their_own_session_and_reject_replaced_photos() {
    let mut app = app();
    app.resize(DESKTOP);
    let (a, mut a_rx) = attach(&mut app, 0, 1);
    let (b, mut b_rx) = attach(&mut app, 1, 1);
    let rooms = |photo| {
        let Notice::Rooms(mut rows) = listing(12) else {
            unreachable!()
        };
        rows[0].avatar = Some(photo);
        Notice::Rooms(rows)
    };
    for session in [a, b] {
        app.notice(session, Notice::Ready(None));
        app.notice(session, rooms(42));
    }
    app.draw(Duration::ZERO);
    let Request::Photo(mut one) = a_rx.try_recv().unwrap() else {
        panic!()
    };
    let Request::Photo(two) = b_rx.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!((one.id, two.id), (42, 42));
    app.notice(a, rooms(43));
    assert_eq!(
        one.cancel.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    );
    let image = avatars::circular(&app.timeline.route);
    assert_eq!(image.pixels[3], 0);
    assert_eq!(image.pixels[(46 * 92 + 46) * 4 + 3], 255);
    app.notice(a, Notice::Photo(one.generation, Ok(image.clone())));
    app.notice(b, Notice::Photo(two.generation, Ok(image)));
    app.draw(Duration::ZERO);
    let has_image = |app: &Inbox, session| {
        let key = app.accounts.rows[&Conversation { session, local: 7 }];
        let entity = app.cards[&key].entity(&["portrait", "photo"]).unwrap();
        app.ui.world.resolve(entity, PaintStyle::BITMAP).is_some()
    };
    assert!(!has_image(&app, a));
    assert!(has_image(&app, b));
    let Request::Photo(mut next) = a_rx.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(next.id, 43);
    app.notice(a, Notice::End("Disconnected"));
    assert_eq!(
        next.cancel.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    );
}

#[test]
fn message_menu_scopes_links_and_waits_for_delete_confirmation() {
    use host::{MemoryClipboard, Window};
    use syna::{a11y, edit::Clipboard};
    let mut app = app();
    let (session, mut rx) = attach(&mut app, 0, 1);
    app.notice(session, Notice::Ready(None));
    let Notice::Rooms(mut rooms) = listing(1) else {
        unreachable!()
    };
    rooms[0].meta.handle = "@example".into();
    rooms[0].meta.flags = "group".into();
    app.notice(session, Notice::Rooms(rooms));
    app.open(1);
    let mut msg = Message::text(42, "My message");
    msg.native = "42".into();
    msg.own = true;
    app.notice(
        session,
        Notice::History {
            local: 7,
            messages: vec![msg],
            more: false,
        },
    );
    let mut window = Window::new(app, || {});
    let mut clipboard = MemoryClipboard::default();
    window.event(
        Event::Viewport(host::Viewport {
            size: DESKTOP,
            scale: 1.,
        }),
        Duration::ZERO,
        &mut clipboard,
    );
    window.frame(Duration::ZERO, &mut clipboard);
    while rx.try_recv().is_ok() {}
    for label in ["Copy message link", "Delete…"] {
        window.event(
            Event::Key {
                key: Key::Named(NamedKey::ContextMenu),
                pressed: true,
                repeat: false,
                text: None,
                modifiers: Default::default(),
            },
            Duration::ZERO,
            &mut clipboard,
        );
        window.frame(Duration::ZERO, &mut clipboard);
        assert!(window.app.menu.buttons().any(|(_, s)| s == "Edit"));
        let owner = window
            .app
            .menu
            .buttons()
            .find(|(_, s)| *s == label)
            .unwrap()
            .0;
        window.event(
            Event::Access(a11y::Request {
                owner,
                target: a11y::ROOT,
                action: a11y::Action::Click,
                data: None,
            }),
            Duration::ZERO,
            &mut clipboard,
        );
    }
    assert_eq!(clipboard.read().unwrap(), "https://t.me/example/42");
    let live = window.app.live.as_ref().unwrap();
    assert!(live.open);
    assert!(matches!(
        live.panel.confirm,
        Some(Request::Delete { room: 7, id: 42 })
    ));
    assert!(
        !std::iter::from_fn(|| rx.try_recv().ok()).any(|r| matches!(r, Request::Delete { .. }))
    );
}
