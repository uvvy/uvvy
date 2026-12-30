use super::*;
use syna::core::Bitmap;
use syna_declarative::Type;

pub struct Gallery {
    root: Container,
    controls: Entity,
    image: Entity,
    screen: Screen<()>,
    doc: Document,
    pub current: Option<(Conversation, u64)>,
    pub generation: u64,
    pub pixels: Option<Bitmap>,
    pub status: String,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Gallery {
    pub fn new(ui: &mut Ui, parent: Container) -> Self {
        let root = parent.child(ui, Absolute::default());
        fill(ui, root.0, 0x0c1421ff);
        let image = root.child(ui, Stack::default()).0;
        let controls = root.child(ui, Stack::default());
        let mut registry = Registry::<()>::default();
        registry.component::<view::Ink<false>>();
        registry.component::<view::Chip>();
        registry.outputs(
            "gallery",
            &["counter", "status", "caption"].map(|s| (s, Type::Text)),
        );
        Self {
            root,
            controls: controls.0,
            image,
            screen: Arc::new(registry).screen(controls),
            doc: include!(concat!(env!("OUT_DIR"), "/gallery.rs")),
            generation: 0,
            current: None,
            status: String::new(),
            pixels: None,
            stop: None,
        }
    }

    pub fn provide(&self, ui: &Ui, window: &mut syna::a11y::Window) {
        let trees = [
            ("close", "Close gallery"),
            ("back", "Previous photo"),
            ("next", "Next photo"),
        ]
        .into_iter()
        .filter_map(|(key, label)| Some(ui.accessible_button(self.screen.part(key)?, label, None)));
        let title = ["counter", "status", "caption"]
            .into_iter()
            .filter_map(|key| {
                ui.world
                    .resolve(self.screen.part(key)?, Label::TEXT)
                    .map(|r| r.value)
            })
            .collect::<Vec<_>>()
            .join(" ");
        ui.accessibility(window, &title, trees);
    }

    pub fn fit_image(&self, ui: &mut Ui) -> bool {
        let (Some(_), Some(bitmap)) = (self.current, &self.pixels) else {
            return false;
        };
        let canvas = self.screen.entity(&["canvas"]).unwrap();
        let Some(mut slot) = ui.layout.allocated_slot(canvas) else {
            return false;
        };
        let w = f32::from(bitmap.width);
        let h = f32::from(bitmap.height);
        let scale = (slot.size.width / w).min(slot.size.height / h);
        slot.x += (slot.size.width - w * scale) / 2.;
        slot.y += (slot.size.height - h * scale) / 2.;
        slot.size = Size {
            width: w * scale,
            height: h * scale,
        };
        timeline::fit_native(ui, self.image, slot)
    }

    pub fn close(&mut self) {
        self.current = None;
        self.generation += 1;
        self.pixels = None;
        self.status.clear();
        {
            self.stop = None;
        }
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        frame: &mut Frame,
        size: Size,
        accounts: &domain::Accounts,
    ) {
        let Some(((_, key), room, msg)) = self.current.and_then(|id| {
            let room = accounts.store.room(id.0)?;
            Some((id, room, room.messages.get(&id.1).filter(|m| m.is_photo())?))
        }) else {
            if self.current.is_some() {
                self.close();
            }
            timeline::place(ui, self.root.0, size.width, 0., 1., 1.);
            ui.world.clear(self.image, PaintStyle::BITMAP).unwrap();
            return;
        };
        let photos: Vec<_> = room
            .ordered()
            .filter(|m| m.is_photo() && m.album == msg.album)
            .collect();
        let index = photos.iter().position(|m| m.id == key).unwrap_or_default();
        let name = if msg.album == 0 { "Photos" } else { "Album" };
        let label = format!("{name} · {} / {} · {}", index + 1, photos.len(), room.name);
        let model = view::labels(
            "gallery",
            [
                ("counter", label),
                ("status", self.status.clone()),
                ("caption", msg.body.summary().to_owned()),
            ],
        );
        timeline::place(ui, self.root.0, 0., 0., size.width, size.height);
        timeline::place(ui, self.controls, 0., 0., size.width, size.height);
        self.screen.reconcile_with(ui, &self.doc, &model).unwrap();
        self.screen.update(ui, frame).unwrap();
        if let Some(bitmap) = &self.pixels {
            ui.world
                .set(self.image, PaintStyle::BITMAP, bitmap.clone())
                .unwrap();
        } else {
            ui.world.clear(self.image, PaintStyle::BITMAP).unwrap();
        }
    }
}

impl Inbox {
    pub fn show_photo(&mut self, target: Conversation, id: u64) {
        if self.flow.active != Some(target)
            || !self
                .accounts
                .store
                .room(target)
                .and_then(|r| r.messages.get(&id))
                .is_some_and(domain::Message::is_photo)
        {
            return;
        }
        self.gallery.close();
        self.gallery.current = Some((target, id));
        if let Some(live) = &mut self.live {
            self.gallery.pixels = self.timeline.previews.images.get(&id).cloned();
            let (stop, cancel) = tokio::sync::oneshot::channel();
            self.gallery.status = if live.command(
                target.session,
                live::Request::Photo(live::Photo {
                    room: target.local,
                    id,
                    generation: live::PhotoTarget::Viewer(self.gallery.generation),
                    cancel,
                }),
            ) {
                self.gallery.stop = Some(stop);
                "Downloading… · Esc to cancel"
            } else {
                "Account offline"
            }
            .into();
        } else {
            #[cfg(any(test, feature = "fake"))]
            {
                self.gallery.pixels = if id == 92 {
                    Some(self.timeline.route.clone())
                } else {
                    self.timeline.photo.bitmap(&self.ui.world).cloned()
                };
            }
        }
    }

    fn step_photo(&mut self, forward: bool) {
        let Some((target, id)) = self.gallery.current else {
            return;
        };
        let Some(room) = self.accounts.store.room(target) else {
            return;
        };
        let Some(msg) = room.messages.get(&id) else {
            return;
        };
        let photos: Vec<_> = room
            .ordered()
            .filter(|m| m.is_photo() && m.album == msg.album)
            .map(|m| m.id)
            .collect();
        let Some(index) = photos.iter().position(|key| *key == id) else {
            return;
        };
        let next = if forward {
            index + 1
        } else {
            index + photos.len() - 1
        } % photos.len();
        if next != index {
            self.show_photo(target, photos[next]);
        }
    }

    pub fn gallery_input(&mut self, event: &Event) -> bool {
        if self.gallery.current.is_none() {
            return false;
        }
        let action = match event {
            Event::Key {
                key: Key::Named(key),
                pressed: true,
                ..
            } => match key {
                NamedKey::Escape => Some("close"),
                NamedKey::ArrowLeft => Some("back"),
                NamedKey::ArrowRight => Some("next"),
                _ => None,
            },
            Event::Access(r) if r.action == syna::a11y::Action::Click => ["close", "back", "next"]
                .into_iter()
                .find(|k| self.gallery.screen.part(k) == Some(r.owner)),
            Event::Pointer {
                position: p,
                change: PointerChange::Up(PointerButton::Primary),
                ..
            } => ["close", "back", "next"].into_iter().find(|k| {
                self.gallery
                    .screen
                    .part(k)
                    .and_then(|id| self.ui.accessible_bounds(id))
                    .is_some_and(|r| {
                        p[0] >= r.x
                            && p[0] < r.x + r.size.width
                            && p[1] >= r.y
                            && p[1] < r.y + r.size.height
                    })
            }),
            Event::Viewport(_)
            | Event::Focus(_)
            | Event::Occluded(_)
            | Event::Presented(_)
            | Event::CloseRequested
            | Event::Closing => return false,
            _ => None,
        };
        match action {
            Some("close") => self.gallery.close(),
            Some("next") => self.step_photo(true),
            Some("back") => self.step_photo(false),
            _ => {}
        }
        true
    }
}

// A second, distinct offline album item for the trail fixture.
#[cfg(any(test, feature = "fake"))]
pub fn fixture_route() -> Bitmap {
    let mut pixels = vec![];
    for y in 0..128 {
        for x in 0..480 {
            let altitude = 65.
                + 26. * (x as f32 / 72.).sin()
                + 11. * (x as f32 / 18.).cos()
                + 4. * (x as f32 / 7.).sin();
            let color = match y - altitude as i32 {
                0..=2 => [132, 242, 196, 255],
                3.. => [31, 103, 103, 255],
                _ if y % 32 == 0 || x % 60 == 0 => [42, 66, 85, 255],
                _ => [25, 46, 65, 255],
            };
            pixels.extend_from_slice(&color);
        }
    }
    Bitmap {
        width: 480,
        height: 128,
        pixels: pixels.into(),
    }
}
