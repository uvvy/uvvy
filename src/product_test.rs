use super::*;
use std::ops::{Deref, DerefMut};
use syna::{
    a11y::{self, Action, ActionData, NodeId, Request},
    host::{MemoryClipboard, Viewport, Window},
};

const WIDE: Size = Size {
    width: 1060.,
    height: 748.,
};

struct Driver {
    window: Window<Inbox>,
    clipboard: MemoryClipboard,
    now: Duration,
}
impl Deref for Driver {
    type Target = Inbox;
    fn deref(&self) -> &Inbox {
        &self.window.app
    }
}
impl DerefMut for Driver {
    fn deref_mut(&mut self) -> &mut Inbox {
        &mut self.window.app
    }
}

impl Driver {
    fn new(size: Size) -> Self {
        let app = if std::env::var_os("UVVY_CAPTURE_DESKTOP_FONTS").is_some() {
            Inbox::with_fonts(&desktop_fonts())
        } else {
            Inbox::new()
        }
        .unwrap();
        let mut d = Self {
            window: Window::new(app, || {}),
            clipboard: MemoryClipboard::default(),
            now: Duration::ZERO,
        };
        d.event(Event::Viewport(Viewport { size, scale: 1. }));
        d.event(Event::Focus(true));
        d
    }
    fn event(&mut self, event: Event) {
        self.window.event(event, self.now, &mut self.clipboard);
        self.paint();
    }
    fn paint(&mut self) {
        if self.window.pending() {
            self.window.dispatch(self.now, &mut self.clipboard);
        }
        self.window.frame(self.now, &mut self.clipboard);
        let mut tree = a11y::Window::default();
        self.window.app.semantics(&mut tree);
    }
    fn tick(&mut self) {
        self.now += Duration::from_millis(500);
        self.paint();
    }
    fn press(&mut self, key: NamedKey) {
        self.event(Event::Key {
            key: Key::Named(key),
            text: None,
            pressed: true,
            modifiers: Default::default(),
            repeat: false,
        });
    }
    fn ctrl(&mut self, key: &str) {
        self.event(Event::Key {
            key: Key::Character(key.into()),
            text: None,
            pressed: true,
            modifiers: Modifiers {
                control: true,
                ..Default::default()
            },
            repeat: false,
        });
    }
    fn click(&mut self, p: [f32; 2]) {
        for change in [
            PointerChange::Down(PointerButton::Primary),
            PointerChange::Up(PointerButton::Primary),
        ] {
            self.event(Event::Pointer {
                position: p,
                change,
                modifiers: Default::default(),
            });
        }
    }
    fn button(&mut self, id: Entity) {
        let bounds = self.ui.accessible_bounds(id).unwrap();
        self.click([
            bounds.x + bounds.size.width / 2.,
            bounds.y + bounds.size.height / 2.,
        ]);
    }
    fn access_click(&mut self, owner: Entity, target: NodeId) {
        self.event(Event::Access(Request {
            owner,
            target,
            action: Action::Click,
            data: None,
        }));
    }
    fn set_value(&mut self, value: &str) {
        let owner = self.timeline.field.root();
        self.event(Event::Access(Request {
            owner,
            target: a11y::ROOT,
            action: Action::SetValue,
            data: Some(ActionData::Value(value.into())),
        }));
    }
    fn capture(&self, name: &str) {
        if let Some(dir) = std::env::var_os("UVVY_CAPTURE_DIR") {
            let pixels = syna::render::cpu_frame(
                self.extractor.scene(),
                self.size.width as u16,
                self.size.height as u16,
            );
            std::fs::write(
                std::path::PathBuf::from(dir).join(format!("{name}.png")),
                pixels.into_png().unwrap(),
            )
            .unwrap();
        }
    }
}

#[test]
fn keyboard_product_path_survives_switch_during_ack() {
    for size in [SIZE, WIDE] {
        let mut d = Driver::new(size);
        let first = d.chats[&1].target;
        let other = d.chats[&3].target;
        d.event(Event::Commit("Field notes".into()));
        d.press(NamedKey::Enter);
        assert_eq!(d.flow.active, Some(first));
        assert_eq!(d.timeline.list.selected(), Some(98));
        let before = Position::capture(&d.timeline.list);
        d.ctrl("f");
        d.event(Event::Commit("#plans".into()));
        assert!(d.flow.search.as_ref().unwrap().hits.len() > 5);
        d.press(NamedKey::Enter);
        assert_ne!(d.timeline.list.selected(), Some(98));
        d.press(NamedKey::Escape);
        let after = Position::capture(&d.timeline.list);
        assert_eq!(
            (after.leading, after.inset, after.selected),
            (before.leading, before.inset, before.selected)
        );
        assert_eq!(d.flow.focus, Focus::History);
        d.press(NamedKey::Enter);
        d.event(Event::Commit("One coffee please".into()));
        assert_eq!(d.flow.rooms[&first].reply, Some(98));
        d.press(NamedKey::Enter);
        d.tick();
        assert_eq!(d.flow.rooms[&first].sends[0].status, Delivery::Pending);
        d.press(NamedKey::F2);
        d.tick();
        assert_eq!(d.flow.rooms[&first].sends[0].status, Delivery::Uncertain);
        d.press(NamedKey::Escape);
        d.press(NamedKey::Escape);
        d.press(NamedKey::ArrowDown);
        d.press(NamedKey::Enter);
        assert_eq!(d.flow.active, Some(other));
        d.press(NamedKey::Tab);
        d.event(Event::Commit("Community draft".into()));
        d.press(NamedKey::Escape);
        d.press(NamedKey::Escape);
        d.press(NamedKey::ArrowUp);
        d.press(NamedKey::Enter);
        d.press(NamedKey::F2);
        d.tick();
        let state = &d.flow.rooms[&first];
        assert_eq!(state.sends[0].status, Delivery::Confirmed);
        let room = d.accounts.store.room(first).unwrap();
        assert_eq!(
            room.messages
                .values()
                .filter(|m| m.body.summary() == "One coffee please" && m.reply_to == Some(98))
                .count(),
            1
        );
        assert_eq!(d.flow.rooms[&other].draft, "Community draft");
        assert!(d.flow.rooms[&other].sends.is_empty());
        assert_eq!(d.timeline.items.last().unwrap().key, state.sends[0].key);
    }
}

#[test]
fn pointer_and_accessibility_open_find_reply_and_retry() {
    for size in [WIDE, SIZE] {
        let mut d = Driver::new(size);
        d.click([RAIL + 50., HEADER + 30.]);
        let id = d.chats[&1].target;
        assert_eq!(d.flow.active, Some(id));
        d.tick();
        assert!(d.timeline.list.mounted(98).is_some());
        d.capture(if size == WIDE { "wide" } else { "compact" });
        let search = d.timeline.top.part("search").unwrap();
        d.button(search);
        d.set_value("#plans");
        assert_eq!(d.timeline.list.selected(), Some(98));
        let jump = d.timeline.top.part("jump").unwrap();
        d.access_click(jump, a11y::ROOT);
        assert_ne!(d.timeline.list.selected(), Some(98));
        d.access_click(search, a11y::ROOT);
        let reply = d.timeline.bar.part("action").unwrap();
        d.button(reply);
        d.set_value("A reply");
        d.press(NamedKey::F7);
        let send = d.timeline.bar.part("send").unwrap();
        d.button(send);
        d.tick();
        assert_eq!(d.flow.rooms[&id].sends[0].status, Delivery::Failed);
        d.access_click(reply, a11y::ROOT);
        d.tick();
        d.tick();
        assert_eq!(d.flow.rooms[&id].sends[0].status, Delivery::Confirmed);
        let back = d.timeline.top.part("back").unwrap();
        d.button(back);
        let list = d.list.root.0;
        d.access_click(list, NodeId(4));
        assert_eq!(d.flow.active, Some(d.chats[&3].target));
        d.set_value("A standalone message");
        d.access_click(send, a11y::ROOT);
        d.tick();
        d.tick();
        assert_eq!(
            d.timeline.items.last().unwrap().body,
            "A standalone message"
        );
    }
}

#[test]
fn paging_media_and_reflow_preserve_a_fractional_anchor_and_only_follow_at_end() {
    let mut d = Driver::new(WIDE);
    d.press(NamedKey::Enter);
    let id = d.flow.active.unwrap();
    d.timeline.list.apply(ListAction::Scroll(-180.5));
    let before = Position::capture(&d.timeline.list);
    d.tick();
    d.load_older();
    d.event(Event::Viewport(Viewport {
        size: SIZE,
        scale: 1.,
    }));
    let after = Position::capture(&d.timeline.list);
    assert_eq!((after.leading, after.inset), (before.leading, before.inset));
    assert!(d.timeline.cards.len() <= 10);
    d.press(NamedKey::F3);
    assert_eq!(d.flow.rooms[&id].newer, 1);
    assert_eq!(Position::capture(&d.timeline.list).leading, before.leading);
    let jump = d.timeline.top.part("jump").unwrap();
    d.button(jump);
    assert_eq!(d.flow.rooms[&id].newer, 0);
    d.press(NamedKey::F3);
    assert!(d.timeline.end());
    assert_eq!(d.timeline.list.selected(), Some(102));
    d.press(NamedKey::ArrowUp);
    assert_eq!(d.timeline.list.selected(), Some(101));
    assert_eq!(d.flow.focus, Focus::History);
}

#[test]
fn drafts_follow_conversations_and_filters_restore_partial_rows() {
    let mut d = Driver::new(WIDE);
    d.list.apply(ListAction::Select(42));
    d.list.apply(ListAction::Scroll(19.25));
    d.paint();
    let before = Position::capture(&d.list);
    d.press(NamedKey::Enter);
    d.press(NamedKey::Tab);
    d.event(Event::Commit("Work only".into()));
    d.ctrl("3");
    assert_eq!(d.count, 1);
    assert_eq!(d.list.selected(), Some(42));
    d.ctrl("2");
    d.ctrl("1");
    assert_eq!(d.list.selected(), Some(42));
    let after = Position::capture(&d.list);
    assert_eq!((after.leading, after.inset), (before.leading, before.inset));
    d.open(3);
    d.paint();
    assert_eq!(d.timeline.field.editor().text(), "");
    d.press(NamedKey::Tab);
    d.ctrl("z");
    assert_eq!(d.timeline.field.editor().text(), "");
    d.open(42);
    d.paint();
    assert_eq!(d.timeline.field.editor().text(), "Work only");
    assert_eq!(
        d.timeline.field.focused(&d.ui),
        d.flow.focus == Focus::Composer
    );
}

#[test]
fn unresolved_delivery_requires_user_check_and_cannot_duplicate() {
    let mut d = Driver::new(SIZE);
    d.press(NamedKey::Enter);
    let id = d.flow.active.unwrap();
    d.press(NamedKey::F8);
    d.event(Event::Commit("Check first".into()));
    d.press(NamedKey::Enter);
    d.tick();
    d.tick();
    assert_eq!(d.flow.rooms[&id].sends[0].status, Delivery::Review);
    d.press(NamedKey::F2);
    d.press(NamedKey::F2);
    d.tick();
    assert_eq!(d.flow.rooms[&id].sends[0].status, Delivery::Review);
    let check = d.timeline.bar.part("action").unwrap();
    d.button(check);
    d.tick();
    assert_eq!(d.flow.rooms[&id].sends[0].status, Delivery::Confirmed);
    assert_eq!(
        d.timeline
            .items
            .iter()
            .filter(|c| c.body == "Check first")
            .count(),
        1
    );
}

#[test]
fn restart_restores_cursor_draft_and_receipt_without_resending() {
    for size in [SIZE, WIDE] {
        let path = std::env::temp_dir().join(format!(
            "uvvy-fixture-{}-{}.json",
            std::process::id(),
            size.width
        ));
        let mut d = Driver::new(size);
        d.state_path = Some(path.clone());
        d.press(NamedKey::ArrowDown);
        d.press(NamedKey::Enter);
        let id = d.flow.active.unwrap();
        d.event(Event::Commit("Once only".into()));
        d.press(NamedKey::Enter);
        d.tick();
        d.press(NamedKey::F2);
        d.event(Event::Commit("Another thought".into()));
        d.timeline.list.apply(ListAction::Scroll(-189.75));
        let before = Position::capture(&d.timeline.list);
        d.event(Event::CloseRequested);
        drop(d);
        let mut app = Inbox::new().unwrap();
        app.resize(size);
        app.state_path = Some(path.clone());
        app.read_profile().unwrap();
        let mut restored = Driver {
            window: Window::new(app, || {}),
            clipboard: MemoryClipboard::default(),
            now: Duration::ZERO,
        };
        restored.event(Event::Viewport(Viewport { size, scale: 1. }));
        restored.event(Event::Focus(true));
        std::fs::remove_file(path).unwrap();
        assert_eq!(restored.flow.active, Some(id));
        assert_eq!(restored.flow.focus, Focus::Composer);
        assert!(restored.timeline.field.focused(&restored.ui));
        assert_eq!(restored.timeline.field.editor().text(), "Another thought");
        let after = Position::capture(&restored.timeline.list);
        assert_eq!((after.leading, after.inset), (before.leading, before.inset));
        restored.press(NamedKey::F2);
        restored.tick();
        assert_eq!(
            restored.flow.rooms[&id].sends[0].status,
            Delivery::Confirmed
        );
        assert_eq!(
            restored
                .accounts
                .store
                .room(id)
                .unwrap()
                .messages
                .values()
                .filter(|m| m.body.summary() == "Once only")
                .count(),
            1
        );
        restored.press(NamedKey::F3);
        assert_eq!(restored.accounts.store.room(id).unwrap().messages.len(), 28);
    }
}

#[test]
fn matrix_badges_are_distinct_without_color_and_restricted_rooms_block_writes() {
    let mut d = Driver::new(WIDE);
    d.monochrome();
    d.paint();
    assert_eq!(d.chats[&2].account.tint, d.chats[&3].account.tint);
    for (key, badge) in [(2, "M"), (3, "C")] {
        let disc = d.cards[&key].part("account").unwrap();
        let label = d.ui.world.children(disc).next().unwrap();
        assert_eq!(d.ui.world.resolve(label, Label::TEXT).unwrap().value, badge);
    }
    assert_ne!(d.chats[&2].account.badge, d.chats[&3].account.badge);
    assert_ne!(d.chats[&2].source(), d.chats[&3].source());
    for key in [4, 6] {
        d.open(key);
        d.paint();
        d.press(NamedKey::Tab);
        d.event(Event::Commit("Ignored".into()));
        d.press(NamedKey::Enter);
        let state = &d.flow.rooms[&d.chats[&key].target];
        assert!(state.draft.is_empty() && state.sends.is_empty());
    }
}

#[cfg(feature = "dev")]
#[test]
fn reload_while_composing_preserves_draft_session_and_one_delivery() {
    use host::reload::Snapshot;
    let mut d = Driver::new(WIDE);
    d.press(NamedKey::Enter);
    d.event(Event::Commit("Sent once".into()));
    d.press(NamedKey::Enter);
    d.event(Event::Commit("Keep this draft".into()));
    d.tick();
    let id = d.flow.active.unwrap();
    let key = d.timeline.list.selected().unwrap();
    let original = d.timeline.cards[&key].part("body").unwrap();
    let mut dev = d.development().unwrap();
    let editor = d.timeline.field.root();
    let before = d.ui.accessible_bounds(editor).unwrap();
    let selection = d.timeline.field.editor().selection();
    let mut snapshot = Snapshot::read(1, dev.paths());
    snapshot.files[3].1 = Ok(include_str!("../ui/composer.syna")
        .replace("columns=[1fr,22,26,36]", "columns=[1fr,22,26,56]")
        .into());
    snapshot.files[4].1 = Ok(include_str!("../ui/message.syna")
        .replace("#142536", "#ffae55")
        .into());
    dev.apply_snapshot(&mut d, snapshot);
    d.paint();
    assert_eq!(d.timeline.field.root(), editor);
    assert_eq!(d.timeline.field.editor().selection(), selection);
    let resized = d.ui.accessible_bounds(editor).unwrap();
    assert!((before.size.width - resized.size.width - 20.).abs() < 1.);
    assert_eq!(d.timeline.cards[&key].part("body"), Some(original));
    assert_eq!(
        d.ui.world
            .resolve(original, TextStyle::COLOR)
            .unwrap()
            .value,
        0xffae55ff
    );
    let mut bad = Snapshot::read(2, dev.paths());
    bad.files[4].1 = Ok(include_str!("../ui/message.syna")
        .replace("message.body", "message.invalid")
        .into());
    dev.apply_snapshot(&mut d, bad);
    d.paint();
    assert_eq!(d.timeline.list.selected(), Some(key));
    assert_eq!(
        d.ui.world
            .resolve(original, TextStyle::COLOR)
            .unwrap()
            .value,
        0xffae55ff
    );
    d.timeline.list.apply(ListAction::First);
    d.paint();
    assert!(!d.ui.world.contains(original));
    d.timeline.list.apply(ListAction::Last);
    d.tick();
    let recycled = d.timeline.cards[&key].part("body").unwrap();
    assert_eq!(
        d.ui.world
            .resolve(recycled, TextStyle::COLOR)
            .unwrap()
            .value,
        0xffae55ff
    );
    assert_eq!(d.timeline.field.editor().text(), "Keep this draft");
    assert_eq!(d.flow.active, Some(id));
    assert_eq!(d.flow.rooms[&id].sends.len(), 1);
    assert_eq!(d.flow.rooms[&id].sends[0].status, Delivery::Confirmed);
    assert!(!d.window.pending());
}

#[test]
fn queued_reply_keeps_its_destination_while_a_second_account_is_active() {
    for (from, to) in [(1, 3), (3, 1), (2, 3), (3, 2)] {
        let mut d = Driver::new(WIDE);
        d.open(from);
        d.paint();
        let origin = d.chats[&from].target;
        let other = d.chats[&to].target;
        d.press(NamedKey::F2);
        d.press(NamedKey::Enter);
        d.event(Event::Commit("Keep destination".into()));
        d.press(NamedKey::Enter);
        d.tick();
        assert_eq!(d.flow.rooms[&origin].sends[0].status, Delivery::Local);
        d.press(NamedKey::F2);
        d.open(to);
        d.paint();
        d.event(Event::Commit("Private draft".into()));
        d.tick();
        d.tick();
        assert_eq!(d.flow.rooms[&origin].sends[0].status, Delivery::Confirmed);
        assert!(d.flow.rooms[&other].sends.is_empty());
        assert_eq!(d.timeline.field.editor().text(), "Private draft");
        assert_eq!(
            d.accounts
                .store
                .room(origin)
                .unwrap()
                .messages
                .values()
                .filter(|m| m.body.summary() == "Keep destination" && m.reply_to.is_some())
                .count(),
            1
        );
    }
}

#[test]
fn combined_search_accepts_ime_and_escape_keeps_draft_and_scroll() {
    let mut d = Driver::new(WIDE);
    d.press(NamedKey::Enter);
    d.press(NamedKey::Tab);
    d.event(Event::Commit("draft".into()));
    assert_eq!(d.timeline.field.editor().text(), "draft");
    let before = Position::capture(&d.timeline.list);
    d.ctrl("k");
    assert!(d.finder.open());
    d.event(Event::Preedit("仮".into(), Some((0, 0))));
    assert_eq!(d.search_field().unwrap().editor().text(), "");
    d.event(Event::Commit("#plans".into()));
    assert_eq!(d.search_field().unwrap().editor().text(), "#plans");
    d.capture("search");
    d.press(NamedKey::ArrowDown);
    d.press(NamedKey::Escape);
    assert!(!d.finder.open());
    assert_eq!(d.timeline.field.editor().text(), "draft");
    assert_eq!(d.flow.focus, Focus::Composer);
    assert_eq!(before.selected, d.timeline.list.selected());
    d.ctrl("k");
    d.event(Event::Commit("from:Iris #plans".into()));
    d.press(NamedKey::Enter);
    assert!(!d.finder.open());
    assert!(
        d.timeline
            .items
            .iter()
            .any(|c| Some(c.key) == d.timeline.list.selected()
                && c.author == "Iris"
                && c.body.contains("#plans"))
    );
}

#[test]
fn combined_keyboard_and_accessibility_reach_beyond_five_results() {
    let mut d = Driver::new(WIDE);
    d.ctrl("k");
    for _ in 0..5 {
        d.press(NamedKey::ArrowDown);
    }
    let list = &d.finder.panel.as_ref().unwrap().list;
    let sixth = list.selected().unwrap();
    assert_eq!(list.rows().nth(5).unwrap().0, sixth);
    let owner = list.root.0;
    d.access_click(owner, NodeId(u128::from(sixth + 1)));
    assert_eq!(d.flow.active, Some(d.chats[&6].target));
}

#[test]
fn narrow_search_can_label_save_and_reopen_from_keyboard() {
    let mut d = Driver::new(Size {
        width: 360.,
        height: 550.,
    });
    d.ctrl("k");
    d.event(Event::Commit("Field notes".into()));
    d.ctrl("b");
    d.event(Event::Commit("weekend".into()));
    d.press(NamedKey::Enter);
    assert_eq!(d.finder.labels(d.chats[&1].target, None), "weekend");
    d.ctrl("l");
    d.event(Event::Commit("tag:weekend".into()));
    d.ctrl("s");
    d.event(Event::Commit("Planning".into()));
    d.press(NamedKey::Enter);
    d.ctrl("l");
    d.press(NamedKey::Tab);
    d.capture("collections");
    for _ in 0..13 {
        d.press(NamedKey::ArrowDown);
    }
    d.press(NamedKey::Enter);
    d.press(NamedKey::Enter);
    assert_eq!(d.search_field().unwrap().editor().text(), "tag:weekend");
    d.press(NamedKey::Enter);
    assert_eq!(d.flow.active, Some(d.chats[&1].target));
}

#[test]
fn rich_cards_poll_reaction_copy_and_album_navigation() {
    use syna::edit::Clipboard;
    let mut d = Driver::new(WIDE);
    d.open(1);
    d.tick();
    d.timeline.list.apply(ListAction::Select(95));
    let offset = d.timeline.list.row_top(93).unwrap();
    d.timeline.list.apply(ListAction::Scroll(offset));
    d.paint();
    d.capture("rich-cards");
    let id = d.flow.active.unwrap();
    let body = d.timeline.cards[&95].part("body").unwrap();
    let bounds = d.ui.accessible_bounds(body).unwrap();
    d.click([bounds.x + 32., bounds.y + 30.]);
    let poll = |d: &Driver| match &d.accounts.store.room(id).unwrap().messages[&95].body {
        domain::Body::Poll(p) => p
            .choices
            .iter()
            .map(|c| (c.chosen, c.votes))
            .collect::<Vec<_>>(),
        _ => panic!(),
    };
    assert_eq!(poll(&d)[0], (true, Some(3)));
    d.card_action(rich::Action::Vote(1));
    assert_eq!(&poll(&d)[..2], &[(false, Some(2)), (true, Some(5))]);
    d.card_action(rich::Action::React("👍".into()));
    d.paint();
    d.ctrl("c");
    assert!(d.clipboard.read().unwrap().contains("👍"));
    d.timeline.list.apply(ListAction::Select(93));
    d.ctrl("o");
    d.paint();
    assert_eq!(d.gallery.current, Some((id, 93)));
    d.capture("album");
    d.press(NamedKey::ArrowLeft);
    assert_eq!(d.gallery.current, Some((id, 92)));
    d.press(NamedKey::Escape);
    assert!(d.gallery.current.is_none());
    assert_eq!(d.timeline.list.selected(), Some(93));
}

#[test]
fn forwarding_requires_the_same_session_and_confirmation() {
    let mut d = Driver::new(WIDE);
    d.open(1);
    d.timeline.list.apply(ListAction::Select(98));
    let source = d.flow.active.unwrap();
    let next = d
        .chats
        .values()
        .find(|c| {
            c.target.session == source.session
                && c.key != 1
                && d.accounts.store.room(c.target).unwrap().access == domain::Access::Member
        })
        .unwrap()
        .key;
    d.forward_action();
    d.open(3);
    assert!(d.flow.active.is_none());
    d.open(next);
    let dest = d.flow.active.unwrap();
    assert!(d.flow.rooms[&dest].sends.is_empty());
    d.forward_action();
    assert!(
        d.flow.rooms[&dest]
            .sends
            .last()
            .unwrap()
            .text
            .contains("coffee")
    );
    assert!(d.forward.is_none());
}

#[test]
fn album_tiles_open_independently_and_replies_target_the_clicked_photo() {
    for size in [SIZE, WIDE] {
        let mut d = Driver::new(size);
        d.open(1);
        d.timeline.list.apply(ListAction::Select(93));
        let offset = d.timeline.list.row_top(93).unwrap();
        d.timeline.list.apply(ListAction::Scroll(offset));
        d.paint();
        let target = d.flow.active.unwrap();
        assert!(d.timeline.list.row_top(92).is_none());
        for id in [93, 92] {
            let pixels = d.timeline.cards[&93].pixels(&id.to_string()).unwrap();
            assert!(d.ui.world.resolve(pixels, PaintStyle::BITMAP).is_some());
            d.button(pixels);
            assert_eq!(d.gallery.current, Some((target, id)));
            d.press(NamedKey::Escape);
            assert_eq!(d.timeline.selected_message(), Some(id));
        }
        d.action();
        assert_eq!(d.flow.rooms[&target].reply, Some(92));
    }
}

#[test]
fn bubbles_keep_their_edges_across_the_split_view_breakpoint() {
    let mut d = Driver::new(WIDE);
    d.open(1);
    let target = d.flow.active.unwrap();
    let mut sent = domain::Message::text(1000, "I’ll meet you there.");
    sent.own = true;
    sent.sender = "You".into();
    sent.timestamp = 1798335720;
    d.accounts.store.room_mut(target).unwrap().merge(sent);
    d.refresh_thread();
    for width in [360., 440., 759., 760., 1060., 1440.] {
        let size = Size { width, ..WIDE };
        d.event(Event::Viewport(Viewport { size, scale: 1. }));
        d.timeline.list.apply(ListAction::Last);
        d.paint();
        let bounds = |key| {
            let bubble = d.timeline.cards[&key].entity(&["bubble"]).unwrap();
            d.ui.accessible_bounds(bubble).unwrap()
        };
        let outgoing = bounds(1000);
        let incoming = bounds(100);
        let left = if width >= 760. {
            d.left_width() + 1.
        } else {
            0.
        };
        assert!(
            (outgoing.x + outgoing.size.width - width + 16.).abs() < 1.,
            "{width}: {outgoing:?}"
        );
        assert!(
            (incoming.x - left - 16.).abs() < 1.,
            "{width}: {incoming:?}"
        );
        let field = d.ui.accessible_bounds(d.timeline.field.root()).unwrap();
        let send =
            d.ui.accessible_bounds(d.timeline.bar.part("send").unwrap())
                .unwrap();
        assert!(field.size.width > 200. && field.x + field.size.width < send.x);
        assert!((field.y + field.size.height / 2. - send.y - send.size.height / 2.).abs() < 1.);
        assert!(outgoing.size.width < 230.);
        assert!(incoming.size.width <= 430.);
        if size == WIDE {
            d.capture("conversation");
        } else if width == 360. {
            d.capture("narrow");
        }
    }
}

#[test]
fn desktop_rail_and_conversation_match_reference_dimensions() {
    let mut d = Driver::new(Size {
        width: 954.,
        height: 859.,
    });
    d.paint();
    d.capture("desktop-inbox");
    let list = d.ui.accessible_bounds(d.list.root.0).unwrap();
    assert_eq!((list.x, list.y, list.size.width), (72., 54., 315.));
    let idle = d.ui.accessible_bounds(d.idle_root.0).unwrap();
    assert_eq!((idle.x, idle.size.width), (388., 566.));
    let unread = d.rail.entity(&["unread"]).unwrap();
    d.button(unread);
    assert_eq!(d.flow.folder, 1);
    let all = d.rail.entity(&["all"]).unwrap();
    d.button(all);
    assert_eq!(d.flow.folder, 0);
    d.click([list.x + 40., list.y + 30.]);
    d.paint();
    assert_eq!(d.flow.active, Some(d.chats[&1].target));
    let list = d.ui.accessible_bounds(d.timeline.list.root.0).unwrap();
    assert_eq!((list.y, list.size.height), (55., 758.));
    d.capture("desktop-chat");
    let emoji = d.timeline.bar.part("emoji").unwrap();
    d.button(emoji);
    assert!(d.finder.open());
    d.press(NamedKey::Enter);
    assert!(!d.finder.open());
    assert!(!d.timeline.field.editor().text().is_empty());
}

#[test]
fn native_shortcuts_separate_equal_folder_names_and_collapse_on_short_windows() {
    let mut d = Driver::new(WIDE);
    for (row, group) in [
        (1, "Travel"),
        (2, "Travel"),
        (4, "News"),
        (5, "Work"),
        (7, "Family"),
    ] {
        let id = d.chats[&row].target;
        d.finder.metadata.entry(id).or_default().groups = vec![group.to_owned()];
        d.chats.get_mut(&row).unwrap().tag = group.to_uppercase();
    }
    d.rebuild(false);
    d.paint();
    d.capture("folders");
    for key in [1, 2] {
        let target = d.chats[&key].target;
        let button = d
            .shortcuts
            .buttons(&d.rail)
            .find_map(|(id, folder)| {
                (folder.name == "Travel" && folder.session == target.session).then_some(id)
            })
            .unwrap();
        d.button(button);
        assert_eq!(d.count, 1);
        assert_eq!(d.list.selected(), Some(key));
    }
    d.event(Event::Viewport(Viewport {
        size: Size {
            width: 360.,
            height: 380.,
        },
        scale: 1.,
    }));
    assert!(d.shortcuts.tabs.is_empty());
    let all = d.rail.entity(&["all"]).unwrap();
    d.button(all);
    assert_eq!(d.count, 1000);
}

impl Driver {
    fn menu_at(&mut self, entity: Entity) {
        let b = self.ui.accessible_bounds(entity).unwrap();
        for change in [
            PointerChange::Down(PointerButton::Secondary),
            PointerChange::Up(PointerButton::Secondary),
        ] {
            self.event(Event::Pointer {
                position: [b.x + b.size.width * 0.5, b.y + b.size.height * 0.5],
                change,
                modifiers: Default::default(),
            });
        }
    }

    fn menu_button(&mut self, title: &str) {
        let id = self
            .menu
            .buttons()
            .find(|(_, s)| *s == title)
            .unwrap_or_else(|| {
                panic!(
                    "no {title} in {:?}",
                    self.menu.buttons().map(|(_, s)| s).collect::<Vec<_>>()
                )
            })
            .0;
        self.button(id);
    }
}

#[test]
fn message_menu_targets_clicked_message_and_confirms_forwarding() {
    use syna::edit::Clipboard;
    let mut d = Driver::new(WIDE);
    d.open(1);
    let source = d.flow.active.unwrap();
    let dest = d
        .chats
        .values()
        .find(|c| {
            c.target.session == source.session
                && c.key != 1
                && d.accounts.store.room(c.target).unwrap().access == domain::Access::Member
        })
        .unwrap()
        .clone();
    d.open(dest.key);
    d.open(1);
    d.timeline.list.apply(ListAction::Last);
    d.paint();
    let bubble = d.timeline.cards[&99].entity(&["bubble"]).unwrap();
    d.menu_at(bubble);
    assert_eq!(d.timeline.selected_message(), Some(99));
    d.capture("menu");
    d.menu_button("React with 🔥");
    assert!(
        d.accounts.store.room(source).unwrap().messages[&99]
            .reactions
            .iter()
            .any(|r| r.emoji == "🔥" && r.mine)
    );
    assert!(d.menu.buttons().next().is_none());
    d.press(NamedKey::ContextMenu);
    d.menu_button("Copy text");
    assert_eq!(d.clipboard.read().unwrap(), "Count me in!");
    d.press(NamedKey::ContextMenu);
    d.menu_button("Reply");
    assert_eq!(d.flow.rooms[&source].reply, Some(99));
    assert_eq!(d.flow.focus, Focus::Composer);
    d.action();
    d.menu_at(bubble);
    d.menu_button("Forward");
    d.capture("forward-menu");
    d.menu_button(&rich::excerpt(&dest.name, 22));
    assert_eq!(d.flow.active, Some(dest.target));
    assert!(d.flow.rooms[&dest.target].sends.is_empty());
    let confirm = d.timeline.top.part("jump").unwrap();
    d.button(confirm);
    assert!(
        d.flow.rooms[&dest.target]
            .sends
            .last()
            .unwrap()
            .text
            .contains("Count me in!")
    );
}

#[test]
fn reply_preview_and_wrapping_reactions_are_independent_click_targets() {
    let mut d = Driver::new(Size {
        width: 360.,
        ..WIDE
    });
    d.open(1);
    let source = d.flow.active.unwrap();
    let room = d.accounts.store.room_mut(source).unwrap();
    let photo = room.messages.get_mut(&92).unwrap();
    photo.body = domain::Body::Text(
        "Which of these routes should we take on Saturday morning? Bring a map.".into(),
    );
    let msg = room.messages.get_mut(&99).unwrap();
    msg.reply_to = Some(92);
    for emoji in ["🔥", "👏", "🎉", "😁", "❤️", "🥰", "🤝"] {
        msg.reactions.push(rich::Reaction {
            emoji: emoji.into(),
            mine: emoji == "🔥",
            count: 1,
            peers: vec![],
        });
    }
    d.refresh_thread();
    d.timeline.list.apply(ListAction::Last);
    d.paint();
    d.capture("quotes");
    let row = &d.timeline.cards[&99];
    let image = row
        .entity(&[
            "bubble", "content", "quote", "inset", "panel", "preview", "photo",
        ])
        .unwrap();
    assert!(d.ui.world.resolve(image, PaintStyle::BITMAP).is_some());
    let mut controls = d
        .inline_buttons()
        .into_iter()
        .filter(|(_, a, _)| matches!(a, message::Inline::React(99, _)));
    let first = controls.next().unwrap().0;
    let fire = controls.next().unwrap().0;
    let last = controls.next_back().unwrap().0;
    let bounds = |id| d.ui.accessible_bounds(id).unwrap();
    assert!(bounds(last).y > bounds(first).y);
    assert!(
        bounds(last).y + 22.
            <= bounds(row.entity(&["bubble"]).unwrap()).y
                + bounds(row.entity(&["bubble"]).unwrap()).size.height
    );
    d.button(fire);
    assert!(
        !d.accounts.store.room(source).unwrap().messages[&99]
            .reactions
            .iter()
            .any(|r| r.emoji == "🔥")
    );
    d.button(image);
    assert_eq!(d.timeline.selected_message(), Some(92));
}

#[test]
fn message_menu_dismisses_on_stale_targets_and_respects_restrictions() {
    let mut d = Driver::new(SIZE);
    d.open(1);
    let room = d.flow.active.unwrap();
    d.timeline.list.apply(ListAction::Last);
    d.paint();
    d.press(NamedKey::ContextMenu);
    assert!(d.menu.buttons().any(|(_, s)| s == "Reply"));
    d.click([4., 4.]);
    assert!(d.menu.buttons().next().is_none());
    assert_eq!(d.flow.active, Some(room));
    d.press(NamedKey::ContextMenu);
    let history = d.accounts.store.room_mut(room).unwrap();
    history.access = domain::Access::ReadOnly;
    history.messages.get_mut(&100).unwrap().protected = true;
    d.refresh_thread();
    d.paint();
    assert!(d.menu.buttons().next().is_none());
    d.press(NamedKey::ContextMenu);
    assert_eq!(
        d.menu.buttons().map(|(_, s)| s).collect::<Vec<_>>(),
        ["Personal labels…"]
    );
    d.press(NamedKey::Escape);
    assert!(d.menu.buttons().next().is_none());
}

#[test]
fn message_menu_on_album_photo_replies_to_that_member() {
    let mut d = Driver::new(WIDE);
    d.open(1);
    d.timeline.list.apply(ListAction::Select(93));
    d.paint();
    let tile = d.timeline.cards[&93].tile("92").unwrap();
    d.menu_at(tile);
    assert!(d.menu.buttons().any(|(_, s)| s == "Open photo"));
    d.press(NamedKey::ArrowDown);
    d.press(NamedKey::Enter);
    assert_eq!(d.flow.rooms[&d.flow.active.unwrap()].reply, Some(92));
}
