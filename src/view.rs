use crate::model::Chat;
use std::sync::Arc;
use syna::{
    animation::Frame,
    paint::{Brush, Layer, Shape},
    prelude::*,
    style::Style,
};
use syna_declarative::{
    Component, ComponentContract, Descriptor, Instance, Properties, Registry, Type, Value,
    syntax::{Document, Expr},
    template::Model,
};

#[cfg(feature = "dev")]
pub const CARD: &str = "ui/chat-card.syna";
#[cfg(feature = "dev")]
pub const HEADER: &str = "ui/header.syna";

// Native leaf components. The descriptor supplies colors, text, size and placement.
pub(crate) struct Ink<const DISC: bool> {
    root: Entity,
    label: LabelHandle,
}

impl<const DISC: bool> ComponentContract for Ink<DISC> {
    fn describe() -> Descriptor {
        if DISC {
            Descriptor::new("disc")
                .input::<String>("text")
                .input::<f32>("diameter")
        } else {
            Descriptor::new("caption").input::<String>("text")
        }
    }
}
impl<const DISC: bool> Component for Ink<DISC> {
    fn mount(ui: &mut Ui, parent: Container, _: &Properties) -> Self {
        if DISC {
            let tile = parent.child(
                ui,
                Flex {
                    align: Align::Center,
                    justify: Justify::Center,
                    ..Default::default()
                },
            );
            Self {
                root: tile.0,
                label: tile.label(ui, ""),
            }
        } else {
            let label = parent.label(ui, "");
            Self {
                root: label.0,
                label,
            }
        }
    }
}
impl<const DISC: bool> Instance for Ink<DISC> {
    fn root(&self) -> Entity {
        self.root
    }
    fn update(&mut self, ui: &mut Ui, properties: &Properties, _: &mut Frame) {
        let style = Style::resolve(
            &ui.world,
            self.root,
            if DISC { "disc" } else { "caption" },
            Default::default(),
        );
        let colors = Colors::resolve(&ui.world, self.root);
        if let Some(Value::Text(text)) = properties.get("text") {
            ui.world
                .set(self.label.0, Label::TEXT, text.clone())
                .unwrap();
        }
        ui.world
            .set(
                self.label.0,
                TextStyle::SIZE,
                style.font_size.unwrap_or(14.),
            )
            .unwrap();
        ui.world
            .set(
                self.label.0,
                TextStyle::COLOR,
                style.color.map_or(0xffffffff, |c| c.resolve(&colors)),
            )
            .unwrap();
        if let Some(Value::Number(diameter)) = properties.get("diameter") {
            let d = f64::from(diameter.max(1.));
            let shape = Shape::Rounded {
                rect: syna::paint::Rect::new(0., 0., d, d),
                radius: d / 2.,
            };
            let brush = Brush::Solid(style.background.map_or(0x465575ff, |c| c.resolve(&colors)));
            ui.world
                .set(
                    self.root,
                    PaintStyle::LAYERS,
                    vec![Layer::Fill { shape, brush }].into(),
                )
                .unwrap();
        }
    }
}

// A rounded action with the hit area and label centered in the same slot.
pub(crate) struct Chip(Ink<true>);

impl ComponentContract for Chip {
    fn describe() -> Descriptor {
        Descriptor::new("chip").input::<String>("text")
    }
}
impl Component for Chip {
    fn mount(ui: &mut Ui, parent: Container, properties: &Properties) -> Self {
        Self(Ink::<true>::mount(ui, parent, properties))
    }
}
impl Instance for Chip {
    fn root(&self) -> Entity {
        self.0.root
    }
    fn update(&mut self, ui: &mut Ui, properties: &Properties, frame: &mut Frame) {
        self.0.update(ui, properties, frame);
        let id = self.root();
        let placement = ui
            .world
            .resolve(id, Attached::<AbsolutePlacement>::VALUE)
            .unwrap()
            .value;
        let style = Style::resolve(&ui.world, id, "chip", Default::default());
        let hidden = matches!(properties.get("text"),Some(Value::Text(text)) if text.is_empty());
        let color = style
            .background
            .map_or(0, |c| c.resolve(&Colors::resolve(&ui.world, id)));
        let shape = Shape::Rounded {
            rect: syna::paint::Rect::new(
                0.,
                0.,
                placement.width.unwrap_or_default().into(),
                placement.height.unwrap_or_default().into(),
            ),
            radius: 10.,
        };
        let brush = Brush::Solid(if hidden { 0 } else { color });
        ui.world
            .set(
                id,
                PaintStyle::LAYERS,
                vec![Layer::Fill { shape, brush }].into(),
            )
            .unwrap();
    }
}

pub fn registry(card: bool) -> Arc<Registry<()>> {
    let mut r = Registry::default();
    r.component::<Ink<false>>();
    r.component::<Chip>();
    r.component::<Ink<true>>();
    if card {
        r.outputs(
            "chat",
            &[
                ("initials", Type::Text),
                ("color", Type::Text),
                ("badge", Type::Text),
                ("tint", Type::Text),
                ("name", Type::Text),
                ("preview", Type::Text),
                ("draft", Type::Bool),
                ("note", Type::Text),
                ("time", Type::Text),
                ("count", Type::Text),
                ("unread", Type::Bool),
            ],
        );
    } else {
        r.outputs(
            "inbox",
            &[
                ("title", Type::Text),
                ("source", Type::Text),
                ("filter", Type::Text),
                ("total", Type::Text),
                ("all", Type::Bool),
                ("unread", Type::Bool),
                ("drafts", Type::Bool),
            ],
        );
    }
    Arc::new(r)
}

pub fn card(chat: &Chat) -> Model {
    Model {
        values: [
            ("chat.initials".into(), Expr::Text(chat.initials.into())),
            ("chat.color".into(), Expr::Text(chat.color.into())),
            ("chat.badge".into(), Expr::Text(chat.account.badge.into())),
            ("chat.tint".into(), Expr::Text(chat.account.tint.into())),
            (
                "chat.note".into(),
                Expr::Text(format!(
                    "Draft · {}",
                    chat.draft.lines().next().unwrap_or_default()
                )),
            ),
            ("chat.draft".into(), Expr::Bool(!chat.draft.is_empty())),
            ("chat.name".into(), Expr::Text(chat.name.clone())),
            ("chat.preview".into(), Expr::Text(chat.preview.clone())),
            ("chat.time".into(), Expr::Text(chat.time.into())),
            ("chat.count".into(), Expr::Text(chat.unread.to_string())),
            ("chat.unread".into(), Expr::Bool(chat.unread > 0)),
        ]
        .into(),
        ..Default::default()
    }
}

pub fn header(source: &str, query: &str, count: usize, folder: usize, connected: bool) -> Model {
    let filter = if query.is_empty() {
        "Type to filter chats".into()
    } else {
        format!("Search   {query}")
    };
    Model {
        values: [
            (
                "inbox.title".into(),
                Expr::Text(if connected { "Accounts" } else { "Inbox" }.into()),
            ),
            ("inbox.all".into(), Expr::Bool(folder == 0)),
            ("inbox.unread".into(), Expr::Bool(folder == 1)),
            ("inbox.drafts".into(), Expr::Bool(folder == 2)),
            ("inbox.source".into(), Expr::Text(source.into())),
            ("inbox.filter".into(), Expr::Text(filter)),
            ("inbox.total".into(), Expr::Text(count.to_string())),
        ]
        .into(),
        ..Default::default()
    }
}

#[cfg(feature = "dev")]
pub fn parse(path: &str, source: &str) -> Result<Document, String> {
    let doc = syna_declarative::syntax::parse(path, source).map_err(|e| e.to_string())?;
    if path.ends_with(CARD) || path.ends_with(HEADER) {
        validate(&doc, path.ends_with(CARD))?;
    } else {
        validate_thread(&doc, path)?;
    }
    Ok(doc)
}

pub fn validate(doc: &Document, is_card: bool) -> Result<(), String> {
    // Preflight both branches away from the live window, including rows off screen.
    let mut ui = Ui::default();
    let parent = ui.column();

    let registry = registry(is_card);
    let samples = if is_card {
        let mut chats = crate::fixtures::sample_chats().take(3).collect::<Vec<_>>();
        chats[0].draft = "A draft".into();
        vec![card(&chats[0]), card(&chats[2])]
    } else {
        vec![header("", "", 0, 0, false)]
    };
    for model in samples {
        registry
            .mount_with(&mut ui, parent, doc, &model)
            .map_err(|e| e.to_string())?
            .unmount(&mut ui);
    }
    Ok(())
}

pub const TOP: &str = "ui/conversation.syna";
pub const BAR: &str = "ui/composer.syna";
pub const MESSAGE: &str = "ui/message.syna";

pub fn thread_registry(path: &str) -> Arc<Registry<()>> {
    use Type::{Bool, Number, Text};
    let mut r = Registry::default();
    r.component::<Ink<false>>();
    r.component::<Chip>();
    if path.ends_with(TOP) {
        r.outputs(
            "room",
            &[
                ("name", Text),
                ("info", Text),
                ("search", Text),
                ("jump", Text),
            ],
        );
    } else if path.ends_with(BAR) {
        r.outputs(
            "bar",
            &[
                ("source", Text),
                ("action", Text),
                ("send", Text),
                ("hint", Text),
            ],
        );
    } else {
        r.outputs(
            "message",
            &[
                ("author", Text),
                ("body", Text),
                ("detail", Text),
                ("mine", Bool),
                ("quote", Text),
                ("quoted", Bool),
                ("longStatus", Bool),
                ("bodyTop", Number),
            ],
        );
        r.collection(
            "message.tiles",
            &[
                ("id", Type::Id),
                ("left", Number),
                ("top", Number),
                ("width", Number),
                ("height", Number),
                ("x", Number),
                ("y", Number),
                ("w", Number),
                ("h", Number),
                ("status", Text),
            ],
        );
    }
    Arc::new(r)
}

pub fn labels<const N: usize>(group: &str, values: [(&str, String); N]) -> Model {
    Model {
        values: values
            .into_iter()
            .map(|(key, value)| (format!("{group}.{key}"), Expr::Text(value)))
            .collect(),
        ..Default::default()
    }
}

pub fn message(c: &crate::workflow::Card, width: f32, previews: &crate::inline::Previews) -> Model {
    let tiles = c
        .tiles
        .iter()
        .enumerate()
        .map(|(index, tile)| {
            let rect = c.tile_rect(index, width);
            let (w, h, status) = if let Some(bitmap) = previews.images.get(&tile.id) {
                let w = f32::from(bitmap.width);
                let h = f32::from(bitmap.height);
                let scale = (rect.size.width / w).min(rect.size.height / h);
                (w * scale, h * scale, "")
            } else {
                (
                    rect.size.width,
                    rect.size.height,
                    previews
                        .failed
                        .get(&tile.id)
                        .copied()
                        .unwrap_or("Loading preview…"),
                )
            };
            [
                ("id".into(), Expr::Id(tile.id)),
                ("left".into(), Expr::Number(20. + rect.x)),
                ("top".into(), Expr::Number(rect.y)),
                ("width".into(), Expr::Number(rect.size.width)),
                ("height".into(), Expr::Number(rect.size.height)),
                ("x".into(), Expr::Number((rect.size.width - w) / 2.)),
                ("y".into(), Expr::Number((rect.size.height - h) / 2.)),
                ("w".into(), Expr::Number(w)),
                ("h".into(), Expr::Number(h)),
                ("status".into(), Expr::Text(status.into())),
            ]
            .into()
        })
        .collect();
    let detail = if c.tiles.len() > 1 {
        format!("Album · {}  {}", c.tiles.len(), c.detail)
    } else {
        c.detail.clone()
    };
    Model {
        values: [
            ("message.author".into(), Expr::Text(c.author.clone())),
            ("message.body".into(), Expr::Text(c.body.clone())),
            ("message.longStatus".into(), Expr::Bool(detail.len() > 10)),
            ("message.detail".into(), Expr::Text(detail)),
            ("message.mine".into(), Expr::Bool(c.author == "You")),
            ("message.quoted".into(), Expr::Bool(!c.reply.is_empty())),
            ("message.quote".into(), Expr::Text(c.reply.clone())),
            ("message.bodyTop".into(), Expr::Number(c.body_top(width))),
        ]
        .into(),
        collections: [("message.tiles".into(), tiles)].into(),
    }
}

pub fn validate_thread(doc: &Document, path: &str) -> Result<(), String> {
    let mut ui = Ui::default();
    let parent = ui.column();
    let registry = thread_registry(path);
    let (keys, models) = if path.ends_with(TOP) {
        (
            vec!["back", "name", "info", "search", "jump"],
            vec![labels(
                "room",
                ["name", "info", "search", "jump"].map(|k| (k, "Test".into())),
            )],
        )
    } else if path.ends_with(BAR) {
        (
            vec!["source", "hint", "action", "send"],
            vec![labels(
                "bar",
                ["source", "hint", "action", "send"].map(|k| (k, "Test".into())),
            )],
        )
    } else {
        (
            vec!["body", "author", "status"],
            [false, true]
                .map(|media| {
                    message(
                        &crate::workflow::Card {
                            key: 1,
                            body: "Test".into(),
                            spans: vec![],
                            actions: vec![],
                            author: "You".into(),
                            detail: "".into(),
                            reply: if media { "".into() } else { "Quote".into() },
                            tiles: if media {
                                vec![crate::inline::Tile {
                                    key: 1,
                                    id: 1,
                                    album: 0,
                                    dimensions: None,
                                    caption: 0..4,
                                }]
                            } else {
                                vec![]
                            },
                        },
                        320.,
                        &Default::default(),
                    )
                })
                .into(),
        )
    };
    for model in models {
        let mut screen = registry.screen(parent);
        screen
            .reconcile_with(&mut ui, doc, &model)
            .map_err(|e| e.to_string())?;
        for key in &keys {
            if screen.entity(&[key]).is_none() {
                return Err(format!("Missing {key} in {path}"));
            }
        }
        screen.unmount(&mut ui);
    }
    Ok(())
}
