use super::*;
use domain::AccountId;

fn session(n: u64) -> Session {
    Session {
        account: AccountId {
            adapter: "matrix",
            local: n,
        },
        generation: 1,
    }
}
fn hit(s: Session, kind: Scope, id: u64) -> Hit {
    Hit::new(
        Target::Item(s, kind, id.to_string()),
        "Straße café 東京 #Plan!",
        "@maria · group",
    )
}

#[test]
fn every_collection_matches_unicode_and_exact_hashtags() {
    for kind in SCOPES {
        let row = hit(session(1), kind, 1);
        for (q, yes) in [
            ("", true),
            ("STRASSE", true),
            ("CAFE\u{301}", true),
            ("東京", true),
            ("#plan", true),
            ("#pla", false),
            ("#planner", false),
            ("@maria", true),
            ("account:work 東京", true),
            ("account:home", false),
            ("absent", false),
        ] {
            assert_eq!(
                row.matches(&Query::new(q), "Matrix · Work"),
                yes,
                "{kind:?} {q}"
            );
        }
    }
}

#[test]
fn conditions_intersect_and_do_not_match_wrong_dates_or_threads() {
    let fields = || Fields {
        timestamp: 1_704_067_200,
        flags: "unread muted",
        sender: "Zoë",
        thread: Some(9),
        media: "photo",
        tags: "trip 2024",
        role: "admin",
        pack: "Animals",
        ..Default::default()
    };
    assert!(Query::new("is:unread is:muted tag:trip from:zoë date:2024-01-01 type:photo thread:9 role:admin pack:animals").matches(&[],fields()));
    for text in [
        "date:2024-01-02",
        "after:2024-01-01",
        "before:2024-01-01",
        "thread:90",
        "tag:tri",
        "role:member",
        "type:video",
    ] {
        assert!(!Query::new(text).matches(&[], fields()));
    }
}
#[test]
fn stale_pages_logout_and_access_denial_do_not_erase_other_accounts() {
    let mut f = Finder::default();
    let a = session(1);
    let b = session(2);
    for s in [a, b] {
        f.sources.entry(s).or_default().pending = true;
    }
    let page = |n| {
        Ok(Page {
            hits: vec![hit(a, Banned, n)],
            next: "next".into(),
        })
    };
    f.receive(a, 0, page(1));
    f.receive(b, 0, Err("denied"));
    assert_eq!(f.sources[&b].error, Some("denied"));
    assert_eq!(f.sources[&a].hits.len(), 1);
    f.sources.get_mut(&a).unwrap().pending = true;
    f.receive(a, 0, page(1));
    assert_eq!(f.sources[&a].hits.len(), 1);
    f.sources.get_mut(&a).unwrap().pending = true;
    f.receive(a, 0, page(2));
    assert_eq!(f.sources[&a].hits.len(), 2);
    f.forget(a);
    f.receive(a, 0, page(3));
    assert!(!f.sources.contains_key(&a));
    f.change();
    f.sources.entry(a).or_default().pending = true;
    f.receive(a, 0, page(4));
    assert!(f.sources[&a].hits.is_empty());
}

#[test]
fn local_labels_survive_reinterning_and_stay_scoped_to_native_identity() {
    let path = std::env::temp_dir().join(format!(
        "uvvy-search-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let s = session(1);
    let id = Conversation {
        session: s,
        local: 1,
    };
    let mut f = Finder {
        book: Book::load(path.clone()).unwrap(),
        ..Default::default()
    };
    let meta = Metadata {
        native: "!room:server".into(),
        groups: vec!["Tag · native".into()],
        ..Default::default()
    };
    f.metadata.insert(id, meta.clone());
    let mut m = domain::Message::text(100, "private body");
    m.native = "$event".into();
    f.book.labels.insert(f.key(id, None), "friends".into());
    f.book.labels.insert(f.key(id, Some(&m)), "trip".into());
    f.book
        .saved
        .push(("Places".into(), Messages, "tag:trip".into()));
    f.book.save().unwrap();
    assert_eq!(f.metadata[&id].groups, ["Tag · native"]);
    let mut next = Finder {
        book: Book::load(path.clone()).unwrap(),
        ..Default::default()
    };
    let id = Conversation {
        session: Session { generation: 2, ..s },
        local: 84,
    };
    next.metadata.insert(id, meta);
    m.id = 9;
    assert_eq!(next.labels(id, None), "friends");
    assert_eq!(next.labels(id, Some(&m)), "trip");
    assert_eq!(next.book.saved[0].2, "tag:trip");
    next.namespaces
        .insert(id.session, "different profile".into());
    assert_eq!(next.labels(id, None), "");
    let stored = std::fs::read_to_string(&path).unwrap();
    for secret in ["private body", "!room:server", "$event"] {
        assert!(!stored.contains(secret));
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn banned_people_keep_loaded_pages_while_filtering_and_access_is_scoped() {
    let mut app = Inbox::new().unwrap();
    app.open(1);
    let s = app.flow.active.unwrap().session;
    app.show_search(Banned);
    app.finder.sources.entry(s).or_default().pending = true;
    let batch = |start, end| {
        Ok(Page {
            hits: (start..end).map(|id| hit(s, Banned, id)).collect(),
            next: end.to_string(),
        })
    };
    app.finder
        .receive(s, app.finder.generation, batch(1u64, 7u64));
    app.finder.results(&mut app.ui, Banned, "#plan".into());
    app.draw(Duration::ZERO);
    assert_eq!(app.finder.rows.len(), 6);
    app.finder.sources.get_mut(&s).unwrap().pending = true;
    app.finder.receive(s, app.finder.generation, batch(6, 12));
    app.draw(Duration::ZERO);
    assert_eq!(app.finder.rows.len(), 11);
    app.finder.results(&mut app.ui, Banned, "#pla".into());
    app.draw(Duration::ZERO);
    assert!(app.finder.rows.is_empty());
    app.finder.forget(s);
    app.finder.results(&mut app.ui, Banned, "#plan".into());
    app.draw(Duration::ZERO);
    assert!(app.finder.rows.is_empty());
}

#[test]
fn each_collection_filters_real_fixture_rows_and_clears_to_restore_them() {
    let mut app = Inbox::new().unwrap();
    app.open(1);
    app.finder
        .book
        .saved
        .push(("Places".into(), Chats, "is:unread".into()));
    app.show_search(All);
    for (scope, term) in [
        (All, "field notes"),
        (Chats, "is:unread"),
        (Messages, "from:iris #plans"),
        (History, "type:photo"),
        (Folders, "weekend"),
        (Contacts, "jose\u{301}"),
        (Members, "sam"),
        (Admins, "role:admin"),
        (Banned, "rae"),
        (Blocked, "lee"),
        (Stickers, "pack:weekend"),
        (Gifs, "waving"),
        (Emoji, "coffee"),
        (Saved, "places"),
    ] {
        for (text, empty) in [(term, false), ("no-result-e9d1c5", true), ("", false)] {
            app.finder.results(&mut app.ui, scope, text.into());
            app.collect_results();
            assert_eq!(app.finder.rows.is_empty(), empty, "{scope:?} {text}");
        }
    }
}
