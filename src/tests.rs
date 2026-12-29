use super::*;

fn frame(app: &mut Inbox) {
    app.draw(Duration::ZERO);
    let visible = app.list.rows().map(|(key, _)| key).collect::<Vec<_>>();
    assert_eq!(visible, app.cards.keys().copied().collect::<Vec<_>>());
    assert!(app.cards.len() <= ((app.size.height - HEADER) / ROW).ceil() as usize + 1);
}

#[test]
fn same_title_has_distinct_accounts_and_click_targets() {
    let mut app = Inbox::new().unwrap();
    frame(&mut app);
    assert_eq!(app.chats[&1].name, app.chats[&3].name);
    assert_ne!(app.chats[&1].account, app.chats[&3].account);
    app.list.pointer([40., 150.], true);
    assert_eq!(app.list.pointer([40., 150.], false), Some(3));
    frame(&mut app);
    let label = app.header.part("source").unwrap();
    assert_eq!(
        app.ui.world.resolve(label, Label::TEXT).unwrap().value,
        "Matrix · Community"
    );
}

#[test]
fn scrolling_retires_offscreen_views_and_rebinds_by_key() {
    let mut app = Inbox::new().unwrap();
    frame(&mut app);
    let first = app.cards[&1].part("name").unwrap();
    app.list.apply(ListAction::Last);
    frame(&mut app);
    assert_eq!(app.list.selected(), Some(1000));
    assert!(!app.ui.world.contains(first));
    app.list.apply(ListAction::First);
    frame(&mut app);
    assert_ne!(app.cards[&1].part("name"), Some(first));
    assert!(app.draw(Duration::ZERO).transaction.is_none());
}

#[test]
fn clearing_filter_restores_selection_and_partial_row() {
    let mut app = Inbox::new().unwrap();
    app.list.apply(ListAction::Select(25));
    app.list.apply(ListAction::Scroll(19.5));
    frame(&mut app);
    let offset = app.list.offset();
    app.query = "mAtRiX".into();
    app.filter();
    frame(&mut app);
    assert_eq!(app.count, 600);
    assert_eq!(app.list.selected(), Some(2));
    app.query = "no such room".into();
    app.filter();
    frame(&mut app);
    assert!(app.cards.is_empty());
    app.key(Key::Named(NamedKey::Escape), None);
    frame(&mut app);
    assert_eq!(app.list.selected(), Some(25));
    assert_eq!(app.list.offset(), offset);
}

#[cfg(feature = "dev")]
#[test]
fn live_card_edit_survives_recycling_and_invalid_batch() {
    use host::reload::Snapshot;
    let mut app = Inbox::new().unwrap();
    let mut dev = app.development().unwrap();
    let source = include_str!("../ui/chat-card.syna");
    assert_eq!(view::parse(view::CARD, source).unwrap(), app.template);
    app.list.apply(ListAction::Next);
    app.list.apply(ListAction::Scroll(14.5));
    frame(&mut app);
    let name = app.cards[&2].part("name").unwrap();
    let mut update = Snapshot::read(1, dev.paths());
    update.files[1].1 = Ok(source.replace("#132339", "#ffae55").into());
    dev.apply_snapshot(&mut app, update);
    frame(&mut app);
    assert_eq!(app.cards[&2].part("name"), Some(name));
    assert_eq!(app.list.selected(), Some(2));
    assert_eq!(app.list.offset(), 14.5);
    assert_eq!(
        app.ui.world.resolve(name, TextStyle::COLOR).unwrap().value,
        0xffae55ff
    );
    let prior = app.template.clone();
    let heading = app.heading.clone();
    let mut broken = Snapshot::read(2, dev.paths());
    broken.files[0].1 = Ok(include_str!("../ui/header.syna")
        .replace("Inbox", "Changed")
        .into());
    broken.files[1].1 = Ok(source.replace("chat.name", "chat.unknown").into());
    dev.apply_snapshot(&mut app, broken);
    frame(&mut app);
    assert_eq!(app.template, prior);
    assert_eq!(app.heading, heading);
    app.list.apply(ListAction::Last);
    frame(&mut app);
    let next = app.cards[&1000].part("name").unwrap();
    assert_eq!(
        app.ui.world.resolve(next, TextStyle::COLOR).unwrap().value,
        0xffae55ff
    );
}

#[test]
fn closing_a_delivery_gap_refreshes_every_affected_card_once() {
    let mut app = Inbox::new().unwrap();
    frame(&mut app);
    let first = app.chats[&1].target;
    let second = app.chats[&4].target;
    let other = app.chats[&3].clone();
    assert_eq!(first.local, other.target.local);
    assert_ne!(first.session, other.target.session);
    let feed = app.accounts.sources.get_mut(&first.session).unwrap();
    let a = feed.incoming(first.local);
    let b = feed.incoming(second.local);
    app.receive(b.clone());
    assert_eq!(app.chats[&4].unread, 1);
    app.receive(a);
    app.receive(b);
    frame(&mut app);
    for (key, preview, unread) in [(1, "New message 1", 4), (4, "New message 2", 2)] {
        let entity = app.cards[&key].part("preview").unwrap();
        assert_eq!(
            app.ui.world.resolve(entity, Label::TEXT).unwrap().value,
            preview
        );
        assert_eq!(app.chats[&key].unread, unread);
    }
    assert_eq!(app.chats[&3], other);
}

#[test]
fn selected_account_can_disconnect_and_leave_during_search() {
    let mut app = Inbox::new().unwrap();
    app.list.apply(ListAction::Select(2));
    app.simulate(NamedKey::F2);
    frame(&mut app);
    let label = app.header.part("source").unwrap();
    assert_eq!(
        app.ui.world.resolve(label, Label::TEXT).unwrap().value,
        "Matrix · Work · Offline"
    );
    assert!(!app.chats[&3].offline);
    app.simulate(NamedKey::F2);
    app.query = "matrix".into();
    app.filter();
    let target = app.chats[&2].target;
    let late = app
        .accounts
        .sources
        .get_mut(&target.session)
        .unwrap()
        .incoming(target.local);
    app.simulate(NamedKey::F4);
    app.receive(late);
    frame(&mut app);
    assert_eq!(app.count, 300);
    assert!(!app.accounts.store.streams.contains_key(&target.session));
    assert!(!app.chats.contains_key(&2));
    app.key(Key::Named(NamedKey::Escape), None);
    frame(&mut app);
    assert_eq!(app.count, 700);
    app.simulate(NamedKey::F3);
    frame(&mut app);
    assert_eq!(
        app.chats[&app.list.selected().unwrap()].preview,
        "New message 1"
    );
}

#[test]
fn filtered_list_tracks_changed_previews_and_empty_accounts() {
    let mut app = Inbox::new().unwrap();
    app.query = "trailhead".into();
    app.filter();
    assert_eq!(app.count, 99);
    app.simulate(NamedKey::F3);
    frame(&mut app);
    assert_eq!(app.count, 98);
    assert!(!app.cards.contains_key(&1));
    app.simulate(NamedKey::F4);
    frame(&mut app);
    assert_eq!(app.count, 0);
    app.key(Key::Named(NamedKey::Escape), None);
    frame(&mut app);
    assert_eq!(app.count, 600);
    app.simulate(NamedKey::F4);
    app.simulate(NamedKey::F4);
    frame(&mut app);
    assert_eq!(app.count, 0);
    assert!(app.cards.is_empty());
}

#[test]
#[ignore = "requires Ubuntu fonts-noto-color-emoji"]
fn desktop_inbox_and_message_share_color_fonts() {
    let now = std::time::Instant::now();
    let stack = desktop_fonts();
    eprintln!(
        "{} faces, {} bytes, {:?}",
        stack.len(),
        stack.iter().map(|face| face.len()).sum::<usize>(),
        now.elapsed()
    );
    let mut app = Inbox::with_fonts(&stack).unwrap();
    let title = "Клуб 🦀 👩‍💻";
    app.chats.get_mut(&1).unwrap().name = title.into();
    frame(&mut app);
    let name = app.cards[&1].part("name").unwrap();
    let p = app
        .ui
        .layout
        .label(name)
        .unwrap()
        .paragraph
        .as_ref()
        .unwrap();
    assert_eq!(p.missing, 0);
    assert!(
        p.lines
            .iter()
            .flat_map(|l| &l.runs)
            .any(|run| run.font != 0 && run.ink.is_some())
    );
    let start = std::time::Instant::now();
    for _ in 0..10 {
        app.list.apply(ListAction::Scroll(ROW.into()));
        frame(&mut app);
    }
    eprintln!("10 warm scrolls {:?}", start.elapsed());
    app.open(1);
    let id = app.flow.active.unwrap();
    let msg = domain::Message::text(9999, title);
    app.accounts.store.room_mut(id).unwrap().merge(msg);
    app.refresh_thread();
    app.timeline.list.apply(ListAction::Last);
    app.timeline.field.set_text(&mut app.ui, title);
    frame(&mut app);
    let body = app.timeline.cards[&9999].part("body").unwrap();
    let p = app
        .ui
        .layout
        .label(body)
        .unwrap()
        .paragraph
        .as_ref()
        .unwrap();
    assert_eq!(p.missing, 0);
    assert!(
        p.lines
            .iter()
            .flat_map(|l| &l.runs)
            .any(|run| run.font != 0)
    );
    assert_eq!(app.timeline.field.editor().text(), title);
}

#[test]
fn narrow_inbox_reserves_time_and_unread_badge_for_long_chats() {
    let mut app = Inbox::new().unwrap();
    let chat = app.chats.get_mut(&1).unwrap();
    chat.name = "Long chat name ".repeat(10);
    chat.unread = 321;
    chat.preview = "Long preview ".repeat(30);
    app.open(1);
    app.resize(Size {
        width: 760.,
        height: 500.,
    });
    frame(&mut app);
    let card = &app.cards[&1];
    let bounds = |part| app.ui.accessible_bounds(card.part(part).unwrap()).unwrap();
    let name = bounds("name");
    let time = bounds("time");
    let preview = bounds("preview");
    let count = bounds("unread");
    assert!(name.size.width > 0. && name.x + name.size.width < time.x);
    assert!(preview.size.width > 0. && preview.x + preview.size.width < count.x);
    assert!(count.size.width >= 30. && count.x + count.size.width < app.left_width());
    assert_eq!(card.control(&app.ui, "unread").unwrap().1, "99+");
}
