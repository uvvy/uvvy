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
        .entity(&["value"])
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
            .entity(&["code"])
            .unwrap();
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
            folders: vec![],
            meta: search::Metadata::default(),
        })
        .collect();
    let frame = deliver(Notice::Ready(Some(rooms)));
    assert!(frame.transaction.is_some());
    let app = &window.app;
    assert!(!app.live.as_ref().unwrap().open);
    assert_eq!(app.count, 22);
    assert_eq!(app.list.rows().count(), 9);
    for (index, (key, _)) in app.list.rows().enumerate() {
        let label = app.cards[&key].entity(&["name"]).unwrap();
        let bounds = app.ui.accessible_bounds(label).unwrap();
        assert!(bounds.size.width > 0. && bounds.size.height > 0.);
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
    let source = app.header.entity(&["source"]).unwrap();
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
