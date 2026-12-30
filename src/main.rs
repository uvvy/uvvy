#![recursion_limit = "256"]
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod art;
#[cfg(any(test, feature = "fake"))]
mod cache_bench;
mod card_actions;
mod cli;
mod domain;
#[cfg(any(test, feature = "fake"))]
mod fixtures;
mod gallery;
mod inline;
mod interaction;
mod live;
mod message;
mod message_menu;
mod model;
#[cfg(test)]
mod product_test;
mod rail;
#[cfg(any(test, feature = "fake"))]
mod replay;
mod rich;
mod search;
mod session;
mod timeline;
mod view;
mod workflow;

use domain::Conversation;
#[cfg(any(test, feature = "fake"))]
use domain::{Connection, Packet};
use inline::MediaParts;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use syna::messaging::SendError;
use syna::{
    animation::Frame,
    extract::Extractor,
    host::{self, Application, Event, HostContext, Key, NamedKey, Scroll},
    messaging::{Handler, Messenger},
    prelude::*,
    text::Text,
    widgets::accessibility::ListRequest,
};
use syna_declarative::{Registry, Screen, syntax::Document};
use timeline::Timeline;
use view::Parts;
use workflow::{Delivery, Focus, Position, Workflow};

const DESKTOP: Size = Size {
    width: 1060.,
    height: 748.,
};
const ROW: f32 = 62.;
const HEADER: f32 = 54.;
const RAIL: f32 = 72.;
const SIZE: Size = Size {
    width: 440.,
    height: 736.,
};
const BASE: u32 = 0xffffffff;

fn fill(ui: &mut Ui, entity: Entity, color: u32) {
    ui.world
        .set(
            entity,
            PaintStyle::BACKGROUND,
            Background {
                bounds: None,
                color,
            },
        )
        .unwrap();
}

fn bundled_fonts() -> Vec<Arc<[u8]>> {
    vec![
        primary(),
        dejavu::sans::bold().into(),
        dejavu::sans::oblique().into(),
        dejavu::sans::bold_oblique().into(),
        dejavu::sans_mono::regular().into(),
    ]
}

fn desktop_fonts() -> Vec<Arc<[u8]>> {
    let mut stack = bundled_fonts();
    syna_host_winit::extend_system_fonts(
        &mut stack,
        &[
            "Noto Color Emoji",
            "Apple Color Emoji",
            "Segoe UI Emoji",
            "emoji",
            "Noto Sans Symbols 2",
            "Noto Sans Symbols",
            "Noto Sans Devanagari",
            "Noto Sans Bengali",
            "Noto Sans Thai",
            "Noto Sans Tamil",
            "Noto Sans Armenian",
            "Noto Sans Georgian",
        ],
        24 * 1024 * 1024,
    );
    stack
}

fn primary() -> Arc<[u8]> {
    dejavu::sans::regular().into()
}

enum Mail {
    SettingsSaved(bool),
    #[cfg(any(test, feature = "fake"))]
    Fixture(Box<Packet>),
    Live(domain::Session, Box<live::Notice>),
}

struct Inbox {
    live: Option<live::Live>,
    finder: search::Finder,
    root: Container,
    left: Container,
    timeline: Timeline,
    gallery: gallery::Gallery,
    menu: message_menu::Popup,
    forward: Option<card_actions::Forward>,
    flow: Workflow,
    cursor: [f32; 2],
    pressed: Option<Entity>,
    inline_press: Option<(Entity, message::Inline)>,
    selecting: bool,
    #[cfg(any(test, feature = "fake"))]
    next_tick: Option<Duration>,
    #[cfg(any(test, feature = "fake"))]
    state_path: Option<std::path::PathBuf>,

    ui: Ui,
    extractor: Extractor,
    size: Size,
    accounts: domain::Accounts,
    address: Option<Messenger<Mail>>,
    chats: BTreeMap<u64, model::Chat>,
    query: String,
    count: usize,
    list: KeyedList,
    cards: BTreeMap<u64, Screen<()>>,
    registry: Arc<Registry<()>>,
    template: Document,
    rail: Screen<()>,
    folders: Document,
    idle: Screen<()>,
    idle_root: Container,
    highlighted: Option<u64>,
    shortcuts: rail::Rail,
    header: Screen<()>,
    heading: Document,
    before_filter: Option<(u64, f64)>,
    shown: Option<u64>,
    dirty: bool,
}

impl Inbox {
    #[cfg(any(test, feature = "fake"))]
    fn new() -> Result<Self, String> {
        Self::with_fonts(&bundled_fonts())
    }

    #[cfg(any(test, feature = "fake"))]
    fn with_fonts(stack: &[Arc<[u8]>]) -> Result<Self, String> {
        Self::build(stack, domain::Accounts::mixed())
    }

    fn build(
        stack: &[Arc<[u8]>],
        (accounts, chats): (domain::Accounts, BTreeMap<u64, model::Chat>),
    ) -> Result<Self, String> {
        let engine = || Text::new(stack.iter().cloned(), 1024 * 1024);
        let template = include!(concat!(env!("OUT_DIR"), "/chat-card.rs"));
        let heading = include!(concat!(env!("OUT_DIR"), "/header.rs"));
        view::validate(&template, true)?;
        view::validate(&heading, false)?;
        let mut ui = Ui::default();
        ui.layout.set_text(engine()?, 1.);
        let shell = ui.container(Absolute::default());
        fill(&mut ui, shell.0, 0xe1e5e9ff);
        let root = shell.row(&mut ui, 0.);
        fill(&mut ui, root.0, BASE);
        let nav = root.child(&mut ui, Stack::default());
        fill(&mut ui, nav.0, 0x293a4cff);
        ui.world
            .set(nav.0, Attached::<FlexItem>::VALUE, FlexItem::fixed(RAIL))
            .unwrap();
        let rail = view::registry(false).screen(nav);
        let folders = include!(concat!(env!("OUT_DIR"), "/folders.rs"));
        let inbox = root.child(&mut ui, Flex::default());
        ui.world
            .set(inbox.0, Attached::<FlexItem>::VALUE, FlexItem::weighted(1.))
            .unwrap();
        let timeline = Timeline::new(&mut ui, shell, engine()?)?;
        let idle_root = shell.child(&mut ui, Stack::default());
        let idle_doc = include!(concat!(env!("OUT_DIR"), "/empty.rs"));
        let idle = view::registry(false)
            .mount_with(
                &mut ui,
                idle_root,
                &idle_doc,
                &view::header("", "", 0, [0, 0]),
            )
            .map_err(|e| e.to_string())?;
        let banner = inbox.child(&mut ui, Stack::default());
        ui.world
            .set(
                banner.0,
                Attached::<FlexItem>::VALUE,
                FlexItem::fixed(HEADER),
            )
            .unwrap();
        let header = view::registry(false).screen(banner);
        let mut list = KeyedList::new(&mut ui);
        ui.world.attach(inbox.0, list.root.0).unwrap();
        ui.world
            .insert(list.root.0, syna::input::Interactive::default())
            .unwrap();
        ui.world
            .set(
                list.root.0,
                Attached::<FlexItem>::VALUE,
                FlexItem::weighted(1.),
            )
            .unwrap();
        list.replace(chats.keys().map(|&key| (key, ROW)));
        let gallery = gallery::Gallery::new(&mut ui, shell);
        let menu = message_menu::Popup::new(&mut ui, shell);
        let mut app = Self {
            menu,
            gallery,
            forward: None,
            live: None,
            finder: search::Finder::default(),
            root: shell,
            left: root,
            rail,
            folders,
            idle,
            idle_root,
            highlighted: None,
            shortcuts: Default::default(),
            timeline,
            flow: Workflow::default(),
            cursor: [0., 0.],
            pressed: None,
            inline_press: None,
            selecting: false,
            #[cfg(any(test, feature = "fake"))]
            next_tick: None,
            #[cfg(any(test, feature = "fake"))]
            state_path: None,
            ui,
            extractor: Extractor::default(),
            size: SIZE,
            count: chats.len(),
            accounts,
            address: None,
            chats,
            query: String::new(),
            list,
            cards: BTreeMap::new(),
            registry: view::registry(true),
            template,
            header,
            heading,
            before_filter: None,
            shown: None,
            dirty: true,
        };
        app.resize(SIZE);
        Ok(app)
    }

    fn connected_mode(&self) -> bool {
        self.live.is_some()
    }

    fn split(&self) -> bool {
        self.size.width >= 760.
    }
    fn left_width(&self) -> f32 {
        if self.split() {
            RAIL + (self.size.width * 0.33).round().clamp(270., 420.)
        } else {
            self.size.width
        }
    }
    fn left_visible(&self) -> bool {
        self.flow.active.is_none() || self.split()
    }
    fn resize(&mut self, size: Size) {
        self.dirty |= self.size.height != size.height;
        self.size = size;
        let width = self.left_width();
        let x = if self.split() {
            width + 1.
        } else if self.flow.active.is_none() {
            size.width
        } else {
            0.
        };
        let left = if self.left_visible() { 0. } else { -width };
        timeline::place(&mut self.ui, self.left.0, left, 0., width, size.height);
        let w = if self.split() {
            size.width - x
        } else {
            size.width
        };
        let idle = self.flow.active.is_none();
        timeline::place(
            &mut self.ui,
            self.idle_root.0,
            if idle { x } else { size.width },
            0.,
            w,
            size.height,
        );
        timeline::place(
            &mut self.ui,
            self.timeline.pane.0,
            if idle { size.width } else { x },
            0.,
            w,
            size.height,
        );
        if self.timeline.size.width != w
            || self.timeline.size.height != size.height - timeline::TOP - timeline::BAR
        {
            let paper = art::wallpaper(Size {
                width: w,
                height: size.height,
            });
            for panel in [self.idle_root.0, self.timeline.pane.0] {
                self.ui
                    .world
                    .set(panel, PaintStyle::LAYERS, paper.clone())
                    .unwrap();
            }
        }
        self.list.resize_window(
            Size {
                height: (size.height - HEADER).max(0.),
                width: (width - RAIL).max(1.),
            },
            ListAnchor::Leading,
        );
        self.timeline.resize(&mut self.ui, w, size.height);
    }

    fn monochrome(&mut self) {
        for chat in self.chats.values_mut() {
            chat.account.tint = "#536278";
        }
        self.dirty = true;
    }

    fn filter(&mut self) {
        self.rebuild(true)
    }

    fn rebuild(&mut self, query_changed: bool) {
        if self.shortcuts.active.as_ref().is_some_and(|group| {
            !self.finder.metadata.iter().any(|(target, meta)| {
                target.session == group.session && meta.groups.contains(&group.name)
            })
        }) {
            self.shortcuts.active = None;
        }
        let query = search::query::Query::new(&self.query);
        let term = self.query.trim();
        self.finder.invalidate();
        let keys: Vec<_> = self
            .chats
            .values()
            .filter(|chat| {
                self.forward.as_ref().is_none_or(|f| {
                    f.from.session == chat.target.session
                        && self
                            .accounts
                            .store
                            .room(chat.target)
                            .is_some_and(|room| room.access == domain::Access::Member)
                })
            })
            .filter(|chat| {
                self.shortcuts.active.as_ref().is_none_or(|group| {
                    chat.target.session == group.session
                        && self
                            .finder
                            .metadata
                            .get(&chat.target)
                            .is_some_and(|meta| meta.groups.contains(&group.name))
                })
            })
            .filter(|chat| match self.flow.folder {
                1 => chat.unread > 0,
                2 => !chat.draft.is_empty(),
                _ => true,
            })
            .filter(|chat| {
                if term.is_empty() {
                    return true;
                }
                let empty = search::Metadata::default();
                let meta = self.finder.metadata.get(&chat.target).unwrap_or(&empty);
                let groups = meta.groups.join(" ");
                let tags = self.finder.labels(chat.target, None);
                let flags = format!(
                    "{} {} {}",
                    meta.flags,
                    if chat.unread > 0 { "unread" } else { "" },
                    if chat.draft.is_empty() { "" } else { "draft" }
                );
                query.matches(
                    &[
                        &chat.name,
                        chat.account.label,
                        &chat.preview,
                        &chat.draft,
                        &meta.handle,
                        &groups,
                        tags,
                    ],
                    search::query::Fields {
                        account: chat.account.label,
                        flags: &flags,
                        tags,
                        folder: &groups,
                        ..Default::default()
                    },
                )
            })
            .map(|chat| (chat.key, chat.height()))
            .collect();
        if !term.is_empty() && self.before_filter.is_none() {
            self.before_filter = self.list.selected().map(|key| (key, self.list.offset()));
        }
        let keys = if let Some(live) = &self.live {
            let mut rows = keys;
            rows.sort_by_key(|(key, _)| std::cmp::Reverse(live.rank(*key)));
            rows
        } else {
            keys
        };
        self.count = keys.len();
        self.list.replace(keys);
        self.dirty = true;
        if !query_changed {
            return;
        }
        if term.is_empty() {
            if let Some((key, offset)) = self.before_filter.take()
                && self.chats.contains_key(&key)
            {
                self.list.apply(ListAction::Select(key));
                self.list
                    .apply(ListAction::Scroll(offset - self.list.offset()));
            }
        } else {
            self.list.apply(ListAction::First);
        }
    }

    #[cfg(any(test, feature = "fake"))]
    fn receive(&mut self, packet: Packet) {
        let session = packet.target.session;
        let mut refilter = false;
        let follow = self.timeline.end() && self.flow.search.is_none();
        let mut appended = false;
        let mut changed = false;
        for local in self.accounts.store.receive(packet) {
            let target = Conversation { session, local };
            let Some(&key) = self.accounts.rows.get(&target) else {
                continue;
            };
            let chat = self.chats.get_mut(&key).unwrap();
            let prior = chat.clone();
            chat.refresh(&self.accounts.store);
            if chat.offline
                && !prior.offline
                && let Some(state) = self.flow.rooms.get_mut(&target)
            {
                for send in &mut state.sends {
                    if send.status == Delivery::Pending {
                        send.status = Delivery::Uncertain;
                    }
                }
            }
            if self.flow.active == Some(target) {
                changed = true;
                if chat.unread > prior.unread {
                    appended = true;
                    let reading = self.flow.rooms.get_mut(&target).unwrap();
                    if !follow {
                        reading.newer += chat.unread - prior.unread;
                    } else {
                        self.accounts.store.room_mut(target).unwrap().unread = 0;
                        chat.unread = 0;
                    }
                }
            }
            refilter |= self.flow.folder == 1 && prior.unread != chat.unread;
            if *chat == prior {
                continue;
            }
            self.dirty = true;
            refilter |= !self.query.is_empty() && prior.preview != chat.preview;
        }
        if changed {
            self.refresh_thread();
            if follow && appended {
                self.timeline.list.apply(ListAction::Last);
            }
        }
        if refilter {
            self.rebuild(false)
        }
    }

    #[cfg(any(test, feature = "fake"))]
    fn simulate(&mut self, key: NamedKey) {
        if self.connected_mode() {
            return;
        }
        let Some(row) = self.destination() else {
            return;
        };
        let chat = &self.chats[&row];
        let target = chat.target;
        let source = self.accounts.sources.get_mut(&target.session).unwrap();
        let event = match key {
            NamedKey::F2 => source.status(if chat.offline {
                Connection::Online
            } else {
                Connection::Offline
            }),
            NamedKey::F3 if !chat.offline => source.incoming(target.local),
            NamedKey::F4 => {
                if self
                    .flow
                    .active
                    .is_some_and(|id| id.session == target.session)
                {
                    self.close_thread();
                }
                self.flow.rooms.retain(|id, _| id.session != target.session);
                self.accounts.remove(target.session);
                self.chats.retain(|_, c| c.target.session != target.session);
                self.rebuild(false);
                return;
            }
            _ => return,
        };
        self.enqueue(event);
    }

    #[cfg(any(test, feature = "fake"))]
    fn enqueue(&mut self, event: Packet) {
        // A fixture producer is already on the owner thread. If the
        // mailbox is full, the per-session sequencer can stage it directly.
        if let Some(address) = &self.address {
            if let Err(SendError::Full(Mail::Fixture(event))) =
                address.send(Mail::Fixture(Box::new(event)))
            {
                self.receive(*event)
            }
        } else {
            self.receive(event)
        }
    }

    fn draw(&mut self, now: Duration) -> host::Frame {
        if self.finder.open() && self.live.as_ref().is_some_and(|live| live.open) {
            self.close_search();
        }
        self.chrome();
        let connected = self.connected_mode();
        let visible = self.left_visible() && !self.finder.open() && self.gallery.current.is_none();
        let ui = &mut self.ui;
        let selected = self.list.selected();
        let active = self
            .flow
            .active
            .and_then(|id| self.accounts.rows.get(&id).copied());
        let refresh = self.dirty || self.highlighted != active;
        if self.dirty {
            self.shortcuts
                .refresh(&self.chats, &self.finder, self.size.height);
        }
        if self.dirty || self.shown != selected {
            let source = match selected {
                _ if self.forward.is_some() => "Forward to… · Esc cancels".into(),
                Some(key) => self.chats[&key].source(),
                None if self.live.as_ref().is_some_and(live::Live::restoring) => {
                    "Restoring accounts…".into()
                }
                None if connected && self.query.is_empty() && self.flow.folder == 0 => {
                    "No chats yet".into()
                }
                None => "No matches".into(),
            };
            let folder = if self.shortcuts.active.is_some() {
                usize::MAX
            } else {
                self.flow.folder
            };
            let mut model = view::header(&source, &self.query, folder, self.shortcuts.counts);
            self.shortcuts.populate(&mut model);
            self.header
                .reconcile_with(ui, &self.heading, &model)
                .unwrap();
            self.rail.reconcile_with(ui, &self.folders, &model).unwrap();
            for (entity, key) in self.shortcuts.buttons(&self.rail) {
                fill(
                    ui,
                    entity,
                    if self.shortcuts.active.as_ref() == Some(key) {
                        0x17212bff
                    } else {
                        0x293a4cff
                    },
                );
            }
            for (index, key) in ["all", "unread", "drafts"].iter().enumerate() {
                fill(
                    ui,
                    self.rail.entity(&[key]).unwrap(),
                    if folder == index {
                        0x17212bff
                    } else {
                        0x293a4cff
                    },
                );
            }
            self.dirty = false;
            self.shown = selected;
        }

        // rows() intersects the new viewport with the previous mount set.
        // Release each screen's bindings before KeyedList retires its parent.
        let retained: BTreeSet<_> = self.list.rows().map(|(key, _)| key).collect();
        for (_, screen) in self.cards.extract_if(.., |key, _| !retained.contains(key)) {
            screen.unmount(ui);
        }
        let mut mounted = BTreeSet::new();
        self.list.reconcile(ui, |ui, key| {
            let row = ui.container(Stack::default());
            self.cards.insert(key, self.registry.screen(row));
            mounted.insert(key);
            row
        });
        let mut faces = BTreeMap::new();
        if let Some(live) = &mut self.live {
            let mut targets = if visible && !live.open {
                self.list
                    .rows()
                    .map(|(key, _)| self.chats[&key].target)
                    .collect()
            } else {
                BTreeSet::new()
            };
            if let Some(active) = self.flow.active
                && !live.open
            {
                for local in self
                    .timeline
                    .list
                    .rows()
                    .filter_map(|(key, _)| self.timeline.items.iter().find(|c| c.key == key))
                    .flat_map(|c| {
                        c.reactions
                            .iter()
                            .flat_map(|(_, r)| r.participants().iter().copied())
                    })
                {
                    let peer = Conversation {
                        session: active.session,
                        local,
                    };
                    targets.insert(peer);
                    if let Some(bitmap) = live.avatar(peer) {
                        faces.insert(local, bitmap.clone());
                    }
                }
            }
            live.show_avatars(targets);
        }

        let mut frame = Frame::new(now, ui.reduced_motion);
        self.header.update(ui, &mut frame).unwrap();
        self.rail.update(ui, &mut frame).unwrap();
        if self.flow.active.is_none() {
            self.idle.update(ui, &mut frame).unwrap();
        }
        for (key, entity) in self.list.rows() {
            let current = active == Some(key);
            let focused = selected == Some(key) && self.flow.focus == Focus::Inbox;
            fill(
                ui,
                entity,
                if current {
                    0x419fd9ff
                } else if focused {
                    0xeef5faff
                } else {
                    BASE
                },
            );
            let card = self.cards.get_mut(&key).unwrap();
            if refresh || mounted.contains(&key) {
                card.reconcile_with(ui, &self.template, &view::card(&self.chats[&key], current))
                    .unwrap();
            }
            card.update(ui, &mut frame).unwrap();
            if let Some(live) = &self.live
                && let Some(slot) = card.entity(&["portrait", "photo"])
            {
                if let Some(image) = live.avatar(self.chats[&key].target) {
                    ui.world
                        .set(slot, PaintStyle::BITMAP, image.clone())
                        .unwrap();
                } else {
                    ui.world.clear(slot, PaintStyle::BITMAP).unwrap();
                }
            }
        }
        self.highlighted = active;
        if self.flow.active.is_some() {
            self.timeline.redraw(
                ui,
                &mut frame,
                self.flow.focus == Focus::History || self.flow.focus == Focus::Search,
                &faces,
            );
        }
        if let (Some(target), Some(live)) = (self.flow.active, &mut self.live) {
            let visible = if live.open || self.finder.open() || self.gallery.current.is_some() {
                Vec::new()
            } else {
                self.timeline.visible_photos()
            };
            self.timeline.previews.request(&visible, target, live);
        }
        self.gallery.draw(ui, &mut frame, self.size, &self.accounts);
        if let Some(live) = &mut self.live {
            live.draw(ui, &mut frame, self.size);
        }
        self.draw_search(&mut frame);
        self.draw_message_menu(&mut frame);
        let ui = &mut self.ui;
        let stats = ui
            .update_frame_with_layout(
                Rect {
                    size: self.size,
                    ..Default::default()
                },
                frame,
                |ui| {
                    let mut changed = self.flow.active.is_some() && self.timeline.fit_editor(ui);
                    if let Some(panel) = &mut self.finder.panel {
                        changed |= panel.fit_editor(ui);
                    }
                    changed |= self.gallery.fit_image(ui);
                    Ok(changed)
                },
            )
            .unwrap();
        let transaction = self
            .extractor
            .extract(&ui.world, &ui.layout, &stats)
            .unwrap();
        host::Frame { transaction, stats }
    }

    fn key(&mut self, key: Key, text: Option<String>) {
        use NamedKey::*;
        let action = match key {
            Key::Named(ArrowUp) => ListAction::Previous,
            Key::Named(ArrowDown) => ListAction::Next,
            Key::Named(PageUp) => ListAction::PageUp,
            Key::Named(PageDown) => ListAction::PageDown,
            Key::Named(Home) => ListAction::First,
            Key::Named(End) => ListAction::Last,
            _ => {
                match key {
                    Key::Named(Escape) => self.query.clear(),
                    Key::Named(Backspace) => {
                        self.query.pop();
                    }
                    Key::Character(_) | Key::Named(Space) => {
                        self.query.push_str(text.as_deref().unwrap_or_default())
                    }
                    _ => return,
                }
                self.filter();
                return;
            }
        };
        self.list.apply(action);
    }
}

impl Handler<Mail, HostContext<'_>> for Inbox {
    fn handle(&mut self, mail: Mail, host: &mut HostContext<'_>) {
        match mail {
            #[cfg(any(test, feature = "fake"))]
            Mail::Fixture(packet) => self.receive(*packet),
            Mail::SettingsSaved(ok) => self.finder.save_failed = !ok,
            Mail::Live(session, notice) => self.notice(session, *notice),
        }
        self.finder.invalidate();
        host.request_redraw();
    }
}

impl Application for Inbox {
    type Message = Mail;
    fn started(&mut self, address: Messenger<Mail>, _: &mut HostContext<'_>) {
        self.finder.start_writer(address.clone());
        self.restore_accounts(&address);
        self.address = Some(address);
    }
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn resources(&mut self) -> (&mut Ui, &mut Extractor) {
        (&mut self.ui, &mut self.extractor)
    }
    fn semantics(&self, window: &mut syna::a11y::Window) {
        self.provide(window)
    }
    fn event(&mut self, event: Event, host: &mut HostContext<'_>) {
        self.interact(event, host);
    }
    fn frame(&mut self, host: &mut HostContext<'_>) -> host::Frame {
        self.schedule(host);
        self.sync_focus();
        let out = self.draw(host.now);
        if self.sync_focus() {
            host.request_redraw();
        }
        host.set_ime_area(
            self.search_field()
                .unwrap_or(&self.timeline.field)
                .caret(&self.ui),
        );
        out
    }

    #[cfg(feature = "dev")]
    fn development(&self) -> Option<host::Development<Self>> {
        if self.connected_mode() {
            return None;
        }
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut dev = host::Development::new(self.root.0, |app: &mut Self| &mut app.ui);
        for path in [
            view::HEADER,
            view::CARD,
            view::TOP,
            view::BAR,
            view::MESSAGE,
        ] {
            dev.resource(
                dir.join(path),
                move |_, text| view::parse(path, text),
                move |app, doc| {
                    if path == view::TOP {
                        app.timeline.title = doc.clone();
                    } else if path == view::BAR {
                        app.timeline.composer = doc.clone();
                    } else if path == view::MESSAGE {
                        app.timeline.template = doc.clone();
                        app.timeline.dirty = true;
                    } else if path == view::HEADER {
                        app.heading = doc.clone();
                        app.dirty = true;
                    } else {
                        app.dirty = true;
                        app.template = doc.clone();
                    }
                },
            );
        }
        dev.diagnostics(|_, message| {
            if let Some(error) = message {
                eprintln!("{error}")
            }
        });
        Some(dev)
    }
}

fn main() -> Result<(), String> {
    let mode = cli::parse(std::env::args().skip(1))?;
    let (mut app, book_path) = match mode {
        cli::Mode::Live => {
            let mut app = Inbox::build(&desktop_fonts(), Default::default())?;
            app.enable_live()?;
            (
                app,
                Some(
                    live::data_dir()
                        .map_err(str::to_owned)?
                        .join("organization.json"),
                ),
            )
        }
        #[cfg(feature = "fake")]
        cli::Mode::Fake => {
            let mut app = Inbox::with_fonts(&desktop_fonts())?;
            app.restore_profile()?;
            let path = app
                .state_path
                .as_ref()
                .map(|p| p.with_added_extension("organization.json"));
            (app, path)
        }
        #[cfg(feature = "fake")]
        cli::Mode::Headless => {
            let mut app = Inbox::new()?;
            app.draw(Duration::ZERO);
            let pixels = syna::render::cpu_frame(
                app.extractor.scene(),
                SIZE.width as u16,
                SIZE.height as u16,
            );
            return std::fs::write("inbox.png", pixels.into_png().unwrap())
                .map_err(|e| e.to_string());
        }
        #[cfg(feature = "fake")]
        cli::Mode::Replay(seed) => {
            println!(
                "{}",
                replay::mixed(seed).map_err(|error| format!("mixed-inbox seed={seed} {error}"))?
            );
            return Ok(());
        }
        #[cfg(feature = "fake")]
        cli::Mode::Bench(count, seed) => {
            println!("{}", cache_bench::bench(count, seed)?);
            return Ok(());
        }
    };
    if let Some(path) = book_path {
        app.finder.book =
            search::Book::load(path).map_err(|e| format!("Cannot load local settings: {e}"))?;
    }
    if std::env::var_os("UVVY_MONO_BADGES").is_some() {
        app.monochrome();
    }
    let online = app.connected_mode();
    syna_host_winit::run(
        app,
        syna_host_winit::Options {
            title: if online {
                "Uvvy · Accounts F9"
            } else {
                "Uvvy"
            }
            .into(),
            size: DESKTOP,
            minimum: Size {
                width: 360.,
                height: 380.,
            },
        },
    )
}

#[cfg(test)]
mod tests;
