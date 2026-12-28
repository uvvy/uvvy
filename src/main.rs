mod cache_bench;
mod cli;
mod domain;
mod fixtures;
mod model;
mod replay;
mod view;

use domain::{Connection, Conversation, Packet};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use syna::{
    animation::Frame,
    extract::Extractor,
    host::{self, Application, Event, HostContext, Key, NamedKey, Scroll},
    messaging::{Handler, Messenger, SendError},
    prelude::*,
    text::Text,
    widgets::accessibility::ListRequest,
};
use syna_declarative::{Registry, Screen, syntax::Document};

const ROW: f32 = 72.;
const HEADER: f32 = 88.;
const SIZE: Size = Size {
    width: 440.,
    height: 736.,
};
const BASE: u32 = 0x141c2bff;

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

struct Inbox {
    ui: Ui,
    extractor: Extractor,
    size: Size,
    accounts: fixtures::Accounts,
    address: Option<Messenger<Packet>>,
    chats: BTreeMap<u64, model::Chat>,
    query: String,
    count: usize,
    list: KeyedList,
    cards: BTreeMap<u64, Screen<()>>,
    registry: Arc<Registry<()>>,
    template: Document,
    header: Screen<()>,
    heading: Document,
    before_filter: Option<(u64, f64)>,
    shown: Option<u64>,
    dirty: bool,
}

impl Inbox {
    fn new() -> Result<Self, String> {
        let template = include!(concat!(env!("OUT_DIR"), "/chat-card.rs"));
        let heading = include!(concat!(env!("OUT_DIR"), "/header.rs"));
        view::validate(&template, true)?;
        view::validate(&heading, false)?;
        let mut ui = Ui::default();
        ui.layout.set_text(
            Text::new([Arc::<[u8]>::from(dejavu::sans::regular())], 1024 * 1024).unwrap(),
            1.,
        );
        let root = ui.column();
        fill(&mut ui, root.0, BASE);
        let banner = root.child(&mut ui, Stack::default());
        fill(&mut ui, banner.0, 0x101725ff);
        ui.world
            .set(
                banner.0,
                Attached::<FlexItem>::VALUE,
                FlexItem::fixed(HEADER),
            )
            .unwrap();
        let header = view::registry(false).screen(banner);
        let mut list = KeyedList::new(&mut ui);
        ui.world.attach(root.0, list.root.0).unwrap();
        ui.world
            .set(
                list.root.0,
                Attached::<FlexItem>::VALUE,
                FlexItem::weighted(1.),
            )
            .unwrap();
        let (accounts, chats) = fixtures::Accounts::mixed();
        list.replace(chats.keys().map(|&key| (key, ROW)));
        let mut app = Self {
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

    fn resize(&mut self, size: Size) {
        self.size = size;
        self.list.resize_window(
            Size {
                height: (size.height - HEADER).max(0.),
                ..size
            },
            ListAnchor::Leading,
        );
    }

    fn filter(&mut self) {
        self.rebuild(true)
    }

    fn rebuild(&mut self, query_changed: bool) {
        let term = self.query.to_lowercase();
        let keys: Vec<_> = self
            .chats
            .values()
            .filter(|chat| {
                [
                    chat.name.as_str(),
                    chat.account.label,
                    chat.preview.as_str(),
                ]
                .iter()
                .any(|field| field.to_lowercase().contains(&term))
            })
            .map(|chat| (chat.key, ROW))
            .collect();
        if !term.is_empty() && self.before_filter.is_none() {
            self.before_filter = self.list.selected().map(|key| (key, self.list.offset()));
        }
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

    fn receive(&mut self, packet: Packet) {
        let session = packet.target.session;
        let mut refilter = false;
        for local in self.accounts.store.receive(packet) {
            let target = Conversation { session, local };
            let Some(&key) = self.accounts.rows.get(&target) else {
                continue;
            };
            let chat = self.chats.get_mut(&key).unwrap();
            let prior = chat.clone();
            chat.refresh(&self.accounts.store);
            if *chat == prior {
                continue;
            }
            self.dirty |= self.list.selected() == Some(key);
            refilter |= !self.query.is_empty() && prior.preview != chat.preview;
            if let Some(screen) = self.cards.get_mut(&key) {
                screen
                    .reconcile_with(&mut self.ui, &self.template, &view::card(chat))
                    .unwrap();
            }
        }
        if refilter {
            self.rebuild(false)
        }
    }

    fn simulate(&mut self, key: NamedKey) {
        let Some(row) = self.list.selected() else {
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
                self.accounts.remove(target.session);
                self.chats.retain(|_, c| c.target.session != target.session);
                self.rebuild(false);
                return;
            }
            _ => return,
        };
        // A fixture producer is already on the owner thread. If the
        // mailbox is full, the per-session sequencer can stage it directly.
        if let Some(address) = &self.address {
            if let Err(SendError::Full(event)) = address.send(event) {
                self.receive(event)
            }
        } else {
            self.receive(event)
        }
    }

    fn draw(&mut self, now: Duration) -> host::Frame {
        let ui = &mut self.ui;
        let selected = self.list.selected();
        if self.dirty || self.shown != selected {
            let source =
                selected.map_or_else(|| "No matches".into(), |key| self.chats[&key].source());
            self.header
                .reconcile_with(
                    ui,
                    &self.heading,
                    &view::header(&source, &self.query, self.count),
                )
                .unwrap();
            self.dirty = false;
            self.shown = selected;
        }

        // rows() intersects the new viewport with the previous mount set.
        // Release each screen's bindings before KeyedList retires its parent.
        let retained: BTreeSet<_> = self.list.rows().map(|(key, _)| key).collect();
        for (_, screen) in self.cards.extract_if(.., |key, _| !retained.contains(key)) {
            screen.unmount(ui);
        }
        self.list.reconcile(ui, |ui, key| {
            let row = ui.container(Stack::default());
            let screen = self
                .registry
                .mount_with(ui, row, &self.template, &view::card(&self.chats[&key]))
                .unwrap();
            self.cards.insert(key, screen);
            row
        });
        let mut frame = Frame::new(now, ui.reduced_motion);
        self.header.update(ui, &mut frame).unwrap();
        for (key, entity) in self.list.rows() {
            fill(
                ui,
                entity,
                if selected == Some(key) {
                    0x293d53ff
                } else {
                    BASE
                },
            );
            self.cards
                .get_mut(&key)
                .unwrap()
                .update(ui, &mut frame)
                .unwrap();
        }
        let stats = ui
            .update_frame(
                Rect {
                    size: self.size,
                    ..Default::default()
                },
                frame,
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

impl Handler<Packet, HostContext<'_>> for Inbox {
    fn handle(&mut self, packet: Packet, host: &mut HostContext<'_>) {
        self.receive(packet);
        host.request_redraw();
    }
}

impl Application for Inbox {
    type Message = Packet;
    fn started(&mut self, address: Messenger<Packet>, _: &mut HostContext<'_>) {
        self.address = Some(address);
    }
    fn ui(&self) -> &Ui {
        &self.ui
    }
    fn resources(&mut self) -> (&mut Ui, &mut Extractor) {
        (&mut self.ui, &mut self.extractor)
    }
    fn semantics(&self, window: &mut syna::a11y::Window) {
        let state = self.list.semantics(|key| {
            let c = &self.chats[&key];
            format!(
                "{}, {}, {}, {} unread",
                c.name,
                c.source(),
                c.preview,
                c.unread
            )
        });
        let list = self
            .list
            .accessibility(&self.ui, state, "Inbox", "Chat", "chats", None);
        self.ui.accessibility(window, "Uvvy", [list]);
    }
    fn event(&mut self, event: Event, host: &mut HostContext<'_>) {
        match event {
            Event::Viewport(view) => self.resize(view.size),
            Event::Key {
                key: Key::Named(key @ (NamedKey::F2 | NamedKey::F3 | NamedKey::F4)),
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } if modifiers == Default::default() => self.simulate(key),
            Event::Key {
                key,
                text,
                pressed: true,
                modifiers,
                ..
            } if !modifiers.control && !modifiers.alt && !modifiers.meta => self.key(key, text),
            Event::Commit(text) => {
                self.query.push_str(&text);
                self.filter();
            }
            Event::Focus(focused) => {
                self.list.apply(ListAction::Focus(focused));
            }
            Event::Scroll(delta) => {
                let amount = match delta {
                    Scroll::Lines([_, y]) => y * ROW,
                    Scroll::Pixels([_, y]) => y,
                };
                self.list.apply(ListAction::Scroll(-f64::from(amount)));
            }
            Event::Pointer {
                position: [x, y],
                change:
                    change @ (PointerChange::Down(PointerButton::Primary)
                    | PointerChange::Up(PointerButton::Primary)),
                ..
            } => {
                self.list
                    .pointer([x, y - HEADER], matches!(change, PointerChange::Down(_)));
            }
            Event::Access(request) => {
                if let Some(ListRequest::List(action)) = self.list.accessible_request(request, None)
                {
                    self.list.apply(action);
                }
            }
            _ => return,
        }
        host.request_redraw();
    }
    fn frame(&mut self, host: &mut HostContext<'_>) -> host::Frame {
        self.draw(host.now)
    }

    #[cfg(feature = "dev")]
    fn development(&self) -> Option<host::Development<Self>> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut dev = host::Development::new(
            self.ui.world.parent(self.list.root.0).unwrap(),
            |app: &mut Self| &mut app.ui,
        );
        for path in [view::HEADER, view::CARD] {
            dev.resource(
                dir.join(path),
                move |_, text| view::parse(path, text),
                move |app, doc| {
                    if path == view::HEADER {
                        app.heading = doc.clone();
                        app.dirty = true;
                    } else {
                        for (key, screen) in &mut app.cards {
                            screen
                                .reconcile_with(&mut app.ui, doc, &view::card(&app.chats[key]))
                                .unwrap();
                        }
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
    match mode {
        cli::Mode::Replay(seed) => {
            println!(
                "{}",
                replay::mixed(seed).map_err(|error| format!("mixed-inbox seed={seed} {error}"))?
            );
            return Ok(());
        }
        cli::Mode::Bench(count, seed) => {
            println!("{}", cache_bench::bench(count, seed)?);
            return Ok(());
        }
        _ => {}
    }
    let mut app = Inbox::new()?;
    if matches!(mode, cli::Mode::Headless) {
        app.draw(Duration::ZERO);
        let pixels =
            syna::render::cpu_frame(app.extractor.scene(), SIZE.width as u16, SIZE.height as u16);
        return std::fs::write("inbox.png", pixels.into_png().unwrap()).map_err(|e| e.to_string());
    }
    syna_host_winit::run(
        app,
        syna_host_winit::Options {
            title: "Uvvy".into(),
            size: SIZE,
            minimum: Size {
                width: 360.,
                height: 260.,
            },
        },
    )
}

#[cfg(test)]
mod tests;
