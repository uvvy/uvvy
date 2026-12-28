use super::*;
use syna::edit::Lines;
use syna_text_field::{MountedField, TextField};
use workflow::{Card, Delivery, Focus, Position};

pub const TOP: f32 = 80.;
pub const BAR: f32 = 122.;

pub fn place(ui: &mut Ui, entity: Entity, x: f32, y: f32, width: f32, height: f32) {
    ui.world
        .set(
            entity,
            Attached::<AbsolutePlacement>::VALUE,
            AbsolutePlacement {
                left: Some(x),
                top: Some(y),
                width: Some(width.max(0.)),
                height: Some(height.max(0.)),
                ..Default::default()
            },
        )
        .unwrap();
}

pub struct Timeline {
    pub pane: Container,
    pub list: KeyedList,
    pub items: Vec<Card>,
    pub cards: BTreeMap<u64, Screen<()>>,
    pub field: MountedField,
    pub top: Screen<()>,
    pub bar: Screen<()>,
    pub title: Document,
    pub composer: Document,
    pub template: Document,
    pub dirty: bool,
    registry: Arc<Registry<()>>,
    pub(crate) measure: Text,
    pub selection: Option<crate::card_actions::Selection>,
    pub copied_link: bool,
    pub photo: syna::assets::Image,
    pub route: syna::core::Bitmap,
    pub previews: inline::Previews,
    pub member: Option<u64>,
    pub(crate) size: Size,
    top_root: Entity,
    bar_root: Entity,
}

fn editor(ui: &mut Ui, pane: Container) -> Result<MountedField, String> {
    let field = TextField::mount(
        ui,
        pane,
        tr!("Message"),
        "",
        Lines::Multiple,
        Size {
            width: 200.,
            height: 38.,
        },
    )
    .ok_or("composer font unavailable")?;
    ui.world
        .set(field.root(), Theme::PANEL, 0x101a2bff)
        .unwrap();
    ui.world.set(field.root(), Theme::TEXT, 0xf5f8ffff).unwrap();
    Ok(field)
}

impl Timeline {
    // Drop undo history, hit targets and mounted message generations on
    // account switches even when the new room has the same numeric keys.
    pub fn reset(&mut self, ui: &mut Ui) {
        for (_, screen) in std::mem::take(&mut self.cards) {
            screen.unmount(ui);
        }
        self.items.clear();
        self.previews.clear();
        self.member = None;
        self.selection = None;
        self.copied_link = false;
        self.list.replace([]);
        self.list.reconcile(ui, |_, _| unreachable!());
        let next = editor(ui, self.pane).unwrap();
        std::mem::replace(&mut self.field, next).unmount(ui);
        self.dirty = true;
    }

    pub fn new(ui: &mut Ui, root: Container, measure: Text) -> Result<Self, String> {
        let pane = root.child(ui, Absolute::default());
        fill(ui, pane.0, 0x101725ff);
        let top = pane.child(ui, Stack::default());
        let bar = pane.child(ui, Stack::default());
        for panel in [top, bar] {
            fill(ui, panel.0, 0x1c283cff);
        }
        let list = KeyedList::new(ui);
        ui.world.attach(pane.0, list.root.0).unwrap();
        ui.world
            .insert(list.root.0, syna::input::Interactive::default())
            .unwrap();
        let field = editor(ui, pane)?;
        let registry = view::thread_registry(view::MESSAGE);
        let title = include!(concat!(env!("OUT_DIR"), "/conversation.rs"));
        let composer = include!(concat!(env!("OUT_DIR"), "/composer.rs"));
        let template = include!(concat!(env!("OUT_DIR"), "/message.rs"));
        for (doc, path) in [
            (&title, view::TOP),
            (&composer, view::BAR),
            (&template, view::MESSAGE),
        ] {
            view::validate_thread(doc, path)?;
        }
        let photo = ui.assets.image(
            &mut ui.world,
            "postcard",
            syna::assets::decode_png(include_bytes!("../assets/postcard.png"))?,
        );
        Ok(Self {
            pane,
            list,
            field,
            items: vec![],
            cards: BTreeMap::new(),
            top_root: top.0,
            bar_root: bar.0,
            top: view::thread_registry(view::TOP).screen(top),
            bar: view::thread_registry(view::BAR).screen(bar),
            title,
            composer,
            template,
            registry,
            selection: None,
            copied_link: false,
            measure,
            photo,
            route: crate::gallery::fixture_route(),
            previews: Default::default(),
            member: None,
            size: Size::default(),
            dirty: true,
        })
    }

    pub fn end(&self) -> bool {
        self.list.row_offset(self.items.len()) - self.list.offset()
            <= f64::from(self.size.height) + 0.5
    }

    pub fn resize(&mut self, ui: &mut Ui, width: f32, height: f32) {
        let size = Size {
            width,
            height: (height - TOP - BAR).max(0.),
        };
        place(ui, self.top_root, 0., 0., width, TOP);
        place(ui, self.bar_root, 0., height - BAR, width, BAR);
        place(ui, self.list.root.0, 0., TOP, width, size.height);
        place(ui, self.field.root(), 24., height - 57., width - 128., 38.);
        if self.size != size {
            self.size = size;
            self.list.resize_window(size, ListAnchor::Leading);
            self.reflow();
        }
    }

    fn reflow(&mut self) {
        let width = (self.size.width - 40.).max(1.);
        let measure = &mut self.measure;
        self.list.replace(self.items.iter().map(|card| {
            let h = card.shape(measure, width).0.paragraph.size.height.ceil();
            let text_height = if card.body.is_empty() && !card.tiles.is_empty() {
                0.
            } else {
                h.max(20.)
            };
            (card.key, card.body_top(width) + text_height + 14.)
        }));
        self.dirty = true;
    }

    pub fn project(&mut self, items: Vec<Card>) {
        let items = inline::group(items);
        if items != self.items {
            if let Some(sel) = &self.selection
                && self.items.iter().find(|c| c.key == sel.key)
                    != items.iter().find(|c| c.key == sel.key)
            {
                self.selection = None;
            }
            // The last member is the visual row key. Appending a photo
            // or deleting that member can change the key under a reader.
            let before = Position::capture(&self.list);
            let replacement = |old: Option<u64>| {
                let key = old?;
                let row = self
                    .items
                    .iter()
                    .find(|c| c.key == key && !c.tiles.is_empty())?;
                if items.iter().any(|c| c.key == key) {
                    return None;
                }
                items
                    .iter()
                    .find(|c| {
                        c.tiles
                            .iter()
                            .any(|t| row.tiles.iter().any(|old| old.id == t.id))
                    })
                    .map(|c| c.key)
            };
            let leading = replacement(before.leading);
            let selected = replacement(before.selected);
            let member = self.selected_message();
            self.items = items;
            self.reflow();
            if leading.is_some() || selected.is_some() {
                Position {
                    leading: leading.or(before.leading),
                    selected: selected.or(before.selected),
                    inset: before.inset,
                }
                .restore(&mut self.list);
                self.member = member;
            }
        }
    }

    #[cfg(feature = "live")]
    pub fn visible_photos(&self) -> Vec<u64> {
        let mut ids = Vec::new();
        for (key, _) in self.list.rows() {
            let row = self.items.iter().find(|c| c.key == key).unwrap();
            let top = self.list.row_top(key).unwrap() as f32;
            for (i, tile) in row.tiles.iter().enumerate() {
                let rect = row.tile_rect(i, self.size.width - 40.);
                if top + rect.y < self.size.height && top + rect.y + rect.size.height > 0. {
                    ids.push(tile.id);
                }
            }
        }
        ids
    }

    pub fn redraw(&mut self, ui: &mut Ui, frame: &mut Frame, selected: bool) {
        self.field.update(
            ui,
            Size {
                width: (self.size.width - 128.).max(1.),
                height: 38.,
            },
        );
        self.top.update(ui, frame).unwrap();
        self.bar.update(ui, frame).unwrap();
        let retained: BTreeSet<_> = self.list.rows().map(|(key, _)| key).collect();
        for (_, screen) in self.cards.extract_if(.., |key, _| !retained.contains(key)) {
            screen.unmount(ui);
        }
        let registry = &self.registry;
        let cards = &mut self.cards;
        let mut created = BTreeSet::new();
        self.list.reconcile(ui, |ui, key| {
            let row = ui.container(Stack::default());
            cards.insert(key, registry.screen(row));
            created.insert(key);
            row
        });
        for (key, row) in self.list.rows() {
            let screen = cards.get_mut(&key).unwrap();
            let color = if self.list.selected() == Some(key) && selected {
                0x283e59ff
            } else if key >= 1 << 63 {
                0x153439ff
            } else {
                0x111b2bff
            };
            fill(ui, row, color);
            if self.dirty || created.contains(&key) {
                let item = self.items.iter().find(|c| c.key == key).unwrap();
                let width = (self.size.width - 40.).max(1.);
                let model = view::message(item, width, &self.previews);
                screen.reconcile_with(ui, &self.template, &model).unwrap();
                if let Some(body) = screen.entity(&["body"]) {
                    let (shape, styles) =
                        item.shape(&mut self.measure, (self.size.width - 40.).max(1.));
                    item.decorate(ui, body, shape, styles, self.selection.as_ref());
                }
                for tile in &item.tiles {
                    let name = tile.id.to_string();
                    let Some(entity) = screen.entity(&[&name, "pixels"]) else {
                        continue;
                    };
                    fill(ui, screen.entity(&[&name]).unwrap(), 0x0c1421ff);
                    if let Some(bitmap) = self.previews.images.get(&tile.id) {
                        ui.world
                            .set(entity, PaintStyle::BITMAP, bitmap.clone())
                            .unwrap();
                    } else {
                        ui.world.clear(entity, PaintStyle::BITMAP).unwrap();
                    }
                }
            }
            screen.update(ui, frame).unwrap();
        }
        self.dirty = false;
    }
}

impl Inbox {
    pub fn refresh_thread(&mut self) {
        if let Some(target) = self.flow.active {
            let room = self.accounts.store.room(target).unwrap();
            let items = self.flow.rooms[&target].project(room);
            if !self.connected_mode() {
                for tile in items.iter().flat_map(|c| &c.tiles) {
                    let pixels = if tile.id == 92 {
                        &self.timeline.route
                    } else {
                        self.timeline.photo.bitmap(&self.ui.world).unwrap()
                    };
                    self.timeline
                        .previews
                        .images
                        .insert(tile.id, pixels.clone());
                }
            }
            if let Some(search) = &mut self.flow.search {
                let selected = search.hits.get(search.index).copied();
                search.update(
                    &items,
                    room,
                    &self.chats[&self.accounts.rows[&target]],
                    &self.flow.rooms[&target],
                    &self.finder,
                );
                search.index = search
                    .hits
                    .iter()
                    .position(|k| Some(*k) == selected)
                    .unwrap_or_default();
            }
            self.timeline.project(items);
            if let Some(search) = &self.flow.search
                && let Some(key) = search.hits.get(search.index)
            {
                self.timeline.select_message(*key);
            }
        }
    }

    pub fn chrome(&mut self) {
        let Some(target) = self.flow.active else {
            return;
        };
        let chat = &self.chats[&self.accounts.rows[&target]];
        let room = self.accounts.store.room(target).unwrap();
        let state = &self.flow.rooms[&target];
        let issue = state
            .sends
            .iter()
            .find(|s| matches!(s.status, Delivery::Failed | Delivery::Review));
        let can_post = room.access == domain::Access::Member;
        let mut info = if room.access == domain::Access::Invited {
            "Invitation".into()
        } else if room.page_generation > 0 && !room.messages.contains_key(&1) {
            "Loading earlier messages…".into()
        } else if chat.offline {
            "Offline · cached history".into()
        } else if room.page_generation > 0 && room.messages.contains_key(&1) {
            "Start of conversation".into()
        } else {
            "Load earlier messages".into()
        };
        let mut jump = if state.newer > 0 {
            format!("↓ {} new", state.newer)
        } else {
            "↓ Latest".into()
        };
        let mut action = if !can_post {
            ""
        } else if state.reply.is_some() {
            "Cancel"
        } else if let Some(send) = issue {
            if send.status == Delivery::Failed {
                "Retry"
            } else {
                "Check"
            }
        } else {
            "Reply"
        };
        let mut hint = if !can_post {
            if room.access == domain::Access::Invited {
                "Invitation pending".into()
            } else {
                "Read-only channel".into()
            }
        } else if state.reply.is_some() {
            workflow::quote(room, state.reply)
        } else if let Some(send) = issue {
            format!("{} · {}", send.status.label(), send.text)
        } else if state.fail_next {
            "Next send will fail".into()
        } else if state.lose_receipt {
            "Next delivery will need review".into()
        } else if !state.draft.is_empty() {
            "Draft · Enter to send".into()
        } else if self.flow.focus == Focus::Composer {
            "Enter to send · Shift + Enter for a new line".into()
        } else {
            "Write a message".into()
        };
        if self.flow.focus == Focus::History && state.reply.is_none() && issue.is_none() {
            if self.timeline.copied_link {
                hint = "Link copied".into();
            } else if let Some(item) = self
                .timeline
                .items
                .iter()
                .find(|c| Some(c.key) == self.timeline.list.selected())
            {
                if item
                    .actions
                    .iter()
                    .any(|(_, a)| matches!(a, rich::Action::Vote(_)))
                {
                    hint = "Vote · click an answer or press Alt + its number".into();
                } else if item
                    .actions
                    .iter()
                    .any(|(_, a)| matches!(a, rich::Action::Reveal))
                {
                    hint = "Click to toggle spoiler · Ctrl+C copies visible text".into();
                } else if item
                    .actions
                    .iter()
                    .any(|(_, a)| matches!(a, rich::Action::Link(_)))
                {
                    hint = "Click an underlined link to copy its address".into();
                } else if can_post && state.draft.is_empty() {
                    hint = "Ctrl+C copy · Ctrl+Shift+R toggle 👍".into();
                }
            }
        }
        let mut submit = if can_post { "Send" } else { "" };
        let mut search = "Find";
        #[cfg(feature = "live")]
        if let Some(live) = &self.live {
            if room.access == domain::Access::Invited {
                action = "Join";
            }
            if live
                .editing
                .as_ref()
                .is_some_and(|(id, _, _)| *id == target)
            {
                action = "Cancel";
                submit = "Save";
                hint = "Editing message".into();
            }
            if live.more.get(&target) == Some(&false) {
                info = "Loaded history".into();
            }
        }
        if let Some(fwd) = self.forward.as_ref().filter(|f| f.to == Some(target)) {
            hint = format!(
                "Ctrl+Shift+F to forward here · Esc cancels · {}",
                rich::excerpt(fwd.message.body.summary(), 30)
            );
        }
        if let Some(find) = &self.flow.search {
            info = if find.hits.is_empty() {
                "No matches".into()
            } else {
                format!("{} of {} matches", find.index + 1, find.hits.len())
            };
            search = "Done";
            jump = "Next ›".into();
            action = "Previous";
            submit = "Next";
            hint = "Loaded history · Ctrl+L clears · Shift+Enter goes back".into();
        }
        let title = view::labels(
            "room",
            [
                ("name", chat.name.clone()),
                ("search", search.into()),
                ("info", info),
                ("jump", jump),
            ],
        );
        let composer = view::labels(
            "bar",
            [
                ("source", chat.source()),
                ("hint", hint),
                ("action", action.into()),
                ("send", submit.into()),
            ],
        );
        let tl = &mut self.timeline;
        tl.top
            .reconcile_with(&mut self.ui, &tl.title, &title)
            .unwrap();
        tl.bar
            .reconcile_with(&mut self.ui, &tl.composer, &composer)
            .unwrap();
        let enabled = can_post || self.flow.search.is_some();
        let w = tl.size.width;
        let h = tl.size.height + TOP;
        place(
            &mut self.ui,
            tl.field.root(),
            if enabled { 24. } else { w },
            h + 65.,
            w - 128.,
            38.,
        );
    }

    pub fn remember(&mut self) {
        if let Some(id) = self.flow.active {
            self.flow.rooms.get_mut(&id).unwrap().position = Some(
                self.flow
                    .search
                    .as_ref()
                    .map_or_else(|| Position::capture(&self.timeline.list), |s| s.origin),
            );
        }
    }
}
