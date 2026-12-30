use super::*;
use syna::edit::Lines;
use syna_text_field::{MountedField, TextField};
use workflow::{Card, Delivery, Position};

pub const TOP: f32 = 55.;
pub const BAR: f32 = 46.;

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

// The editable widget survives descriptor reloads, including its cursor and IME.
// Let the descriptor arrange its slot and move the native sibling into that
// window-space rectangle before Syna publishes the frame's input geometry.
pub fn fit_native(ui: &mut Ui, entity: Entity, rect: Rect) -> bool {
    if ui.layout.allocated_slot(entity) == Some(rect) {
        return false;
    }
    let parent = ui.world.parent(entity).unwrap();
    let origin = ui.layout.allocated_slot(parent).unwrap();
    place(
        ui,
        entity,
        rect.x - origin.x,
        rect.y - origin.y,
        rect.size.width,
        rect.size.height,
    );
    true
}

pub fn prepare_editor(ui: &mut Ui, field: &mut MountedField, well: Entity, color: u32) {
    fill(ui, well, color);
    if let Some(slot) = ui.layout.allocated_slot(field.root())
        && slot.size.width > 0.
        && slot.size.height > 0.
    {
        field.update(ui, slot.size);
    }
}

pub fn fit_editor(ui: &mut Ui, field: &mut MountedField, input: Option<Entity>) -> bool {
    let slot = input
        .and_then(|id| ui.layout.allocated_slot(id))
        .unwrap_or_default();
    if !fit_native(ui, field.root(), slot) {
        return false;
    }
    if slot.size.width > 0. && slot.size.height > 0. {
        field.update(ui, slot.size);
    }
    true
}

pub struct Timeline {
    pub pane: Container,
    pub list: KeyedList,
    pub items: Vec<Card>,
    // Text column width and total virtual row height for each card.
    pub geometry: BTreeMap<u64, Size>,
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
    #[cfg(any(test, feature = "fake"))]
    pub photo: syna::assets::Image,
    #[cfg(any(test, feature = "fake"))]
    pub route: syna::core::Bitmap,
    pub previews: inline::Previews,
    pub member: Option<u64>,
    pub(crate) size: Size,
    top_root: Entity,
    bar_root: Entity,
    editable: bool,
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
        .set(field.root(), Theme::PANEL, 0x00000000)
        .unwrap();
    ui.world.set(field.root(), Theme::TEXT, 0x132339ff).unwrap();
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
        self.geometry.clear();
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
        fill(ui, pane.0, 0x0e1925ff);
        let top = pane.child(ui, Stack::default());
        let bar = pane.child(ui, Stack::default());
        for panel in [top, bar] {
            fill(ui, panel.0, 0xffffffff);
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
        #[cfg(any(test, feature = "fake"))]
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
            geometry: BTreeMap::new(),
            cards: BTreeMap::new(),
            top_root: top.0,
            bar_root: bar.0,
            editable: false,
            top: view::thread_registry(view::TOP).screen(top),
            bar: view::thread_registry(view::BAR).screen(bar),
            title,
            composer,
            template,
            registry,
            selection: None,
            copied_link: false,
            measure,
            #[cfg(any(test, feature = "fake"))]
            photo,
            #[cfg(any(test, feature = "fake"))]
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
        if self.size != size {
            self.size = size;
            self.list.resize_window(size, ListAnchor::Leading);
            self.reflow();
        }
    }

    fn reflow(&mut self) {
        let available = (self.size.width - 54.).max(1.);
        let measure = &mut self.measure;
        self.geometry.clear();
        self.list.replace(self.items.iter().map(|card| {
            let limit = available.min(408.);
            let (shape, _) = card.shape(measure, limit);
            let width = if card.tiles.is_empty() {
                let header = measure
                    .shaped(&card.author, 13., 1., limit)
                    .content_widths()
                    .1
                    .min(180.)
                    + measure
                        .shaped(&card.detail, 11., 1., limit)
                        .content_widths()
                        .1
                    + 20.;
                let quote = card.reply.as_ref().map_or(0., |q| {
                    let text = measure
                        .shaped(&q.excerpt, 13., 1., limit)
                        .content_widths()
                        .1;
                    let name = measure.shaped(&q.author, 12., 1., limit).content_widths().1;
                    16. + text.max(name).max(92.) + if q.thumbnail { 37. } else { 0. }
                });
                (shape.content_widths().1 + 2.)
                    .max(header)
                    .max(quote)
                    .max(card.reaction_width(limit))
                    .ceil()
                    .min(limit)
            } else {
                limit
            };
            let h = if width == limit {
                shape.paragraph.size.height
            } else {
                card.shape(measure, width).0.paragraph.size.height
            }
            .ceil();
            let text_height = if card.body.is_empty() && !card.tiles.is_empty() {
                0.
            } else {
                h.max(20.)
            };
            let height = card.body_top(width) + text_height + 10. + card.footer_height(width);
            self.geometry.insert(card.key, Size { width, height });
            (card.key, height)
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

    pub fn visible_photos(&self) -> Vec<u64> {
        let mut ids = Vec::new();
        for (key, _) in self.list.rows() {
            let row = self.items.iter().find(|c| c.key == key).unwrap();
            let top = self.list.row_top(key).unwrap() as f32;
            if let Some(q) = &row.reply
                && q.thumbnail
                && top + 34. < self.size.height
                && top + 74. > 0.
            {
                ids.push(q.id);
            }
            for (i, tile) in row.tiles.iter().enumerate() {
                let rect = row.tile_rect(i, self.geometry[&key].width);
                if top + rect.y < self.size.height && top + rect.y + rect.size.height > 0. {
                    ids.push(tile.id);
                }
            }
        }
        ids
    }

    pub fn fit_editor(&mut self, ui: &mut Ui) -> bool {
        let input = self
            .bar
            .entity(view::COMPOSER_INPUT)
            .filter(|_| self.editable);
        fit_editor(ui, &mut self.field, input)
    }

    pub fn redraw(
        &mut self,
        ui: &mut Ui,
        frame: &mut Frame,
        selected: bool,
        faces: &BTreeMap<u64, syna::core::Bitmap>,
    ) {
        prepare_editor(
            ui,
            &mut self.field,
            self.bar.entity(view::COMPOSER_WELL).unwrap(),
            0,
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
        for (key, _) in self.list.rows() {
            let screen = cards.get_mut(&key).unwrap();
            let item = self.items.iter().find(|c| c.key == key).unwrap();
            let width = self.geometry[&key].width;
            let focused = self.list.selected() == Some(key) && selected;
            let color = match (item.mine, focused) {
                (true, true) => 0xd3f5c2ff,
                (true, false) => 0xe3ffceff,
                (false, true) => 0xe8f5ffff,
                (false, false) => 0xffffffff,
            };
            if self.dirty || created.contains(&key) {
                let model =
                    view::message(item, width, &self.previews, faces, Some(&mut self.measure));
                screen.reconcile_with(ui, &self.template, &model).unwrap();
                item.decorate_preview(ui, screen, width, &self.previews, faces);
                if let Some(body) = screen.part("body") {
                    let (shape, styles) = item.shape(&mut self.measure, width);
                    item.decorate(ui, body, shape, styles, self.selection.as_ref());
                }
                for tile in &item.tiles {
                    let name = tile.id.to_string();
                    let Some(entity) = screen.pixels(&name) else {
                        continue;
                    };
                    fill(ui, screen.tile(&name).unwrap(), 0x0c1421ff);
                    if let Some(bitmap) = self.previews.images.get(&tile.id) {
                        ui.world
                            .set(entity, PaintStyle::BITMAP, bitmap.clone())
                            .unwrap();
                    } else {
                        ui.world.clear(entity, PaintStyle::BITMAP).unwrap();
                    }
                }
            }
            if let Some(bubble) = screen.entity(&["bubble"]) {
                let height = self.geometry[&key].height;
                ui.world
                    .set(
                        bubble,
                        PaintStyle::LAYERS,
                        view::rounded(width + 22., height - 8., 15., color),
                    )
                    .unwrap();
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
            #[cfg(any(test, feature = "fake"))]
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
            chat.source()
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
        if state.reply.is_some() {
            info = workflow::quote(room, state.reply);
        } else if let Some(send) = issue {
            info = format!("{} · {}", send.status.label(), send.text);
        } else if state.fail_next {
            info = "Next send will fail".into();
        } else if state.lose_receipt {
            info = "Next delivery will need review".into();
        } else if self.timeline.copied_link {
            info = "Link copied".into();
        }
        let mut submit = if can_post { "Send" } else { "" };
        let mut search = "Find";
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
                info = "Editing message".into();
            }
        }
        if let Some(fwd) = self.forward.as_ref().filter(|f| f.to == Some(target)) {
            jump = "Forward here".into();
            info = format!(
                "Esc cancels · {}",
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
        }
        let hint = if !self.timeline.field.editor().text().is_empty() {
            ""
        } else if self.flow.search.is_some() {
            "Search in chat…"
        } else if can_post {
            "Write a message…"
        } else if room.access == domain::Access::Invited {
            "Invitation pending"
        } else {
            "Read-only channel"
        };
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
                ("source", chat.account.badge.into()),
                ("tint", chat.account.tint.into()),
                (
                    "emoji",
                    if can_post && self.flow.search.is_none() {
                        "Emoji".into()
                    } else {
                        String::new()
                    },
                ),
                ("hint", hint.into()),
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
        tl.editable = can_post || self.flow.search.is_some();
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
