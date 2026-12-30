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
            Descriptor::new("caption")
                .input::<String>("text")
                .optional("multiline", false)
                .optional("strong", false)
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
        ui.world
            .set(
                self.label.0,
                TextStyle::SINGLE_LINE,
                !matches!(properties.get("multiline"), Some(Value::Bool(true))),
            )
            .unwrap();
        if let Some(Value::Text(text)) = properties.get("text") {
            if matches!(properties.get("strong"), Some(Value::Bool(true))) {
                ui.world
                    .set(
                        self.label.0,
                        TextStyle::SPANS,
                        vec![syna::text::StyledRange {
                            range: 0..text.len(),
                            style: syna::text::FaceStyle::Strong,
                        }],
                    )
                    .unwrap();
            }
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

pub(crate) struct Symbol(Entity, Option<(String, u32)>);

impl ComponentContract for Symbol {
    fn describe() -> Descriptor {
        Descriptor::new("symbol").input::<String>("text")
    }
}
impl Component for Symbol {
    fn mount(ui: &mut Ui, parent: Container, _: &Properties) -> Self {
        Self(parent.child(ui, Stack::default()).0, None)
    }
}
impl Instance for Symbol {
    fn root(&self) -> Entity {
        self.0
    }
    fn update(&mut self, ui: &mut Ui, properties: &Properties, _: &mut Frame) {
        let Some(Value::Text(name)) = properties.get("text") else {
            return;
        };
        let style = Style::resolve(&ui.world, self.0, "symbol", Default::default());
        let color = style.color.map_or(0x8796a2ff, |c| {
            c.resolve(&Colors::resolve(&ui.world, self.0))
        });
        if self
            .1
            .as_ref()
            .is_some_and(|(n, c)| n == name && *c == color)
        {
            return;
        }
        let size = ui.observe_size(self.0);
        let name = name.clone();
        self.1 = Some((name.clone(), color));
        ui.world
            .bind(self.0, PaintStyle::LAYERS, move |ctx| {
                Ok(crate::art::icon(
                    &name,
                    ctx.read(size)?.unwrap_or_default(),
                    color,
                ))
            })
            .unwrap();
    }
}

// A rounded action with the hit area and label centered in the same slot.
pub(crate) struct Chip(Ink<true>, Option<(u32, bool)>);

impl ComponentContract for Chip {
    fn describe() -> Descriptor {
        Descriptor::new("chip")
            .input::<String>("text")
            .optional("round", false)
    }
}
impl Component for Chip {
    fn mount(ui: &mut Ui, parent: Container, properties: &Properties) -> Self {
        Self(Ink::<true>::mount(ui, parent, properties), None)
    }
}
impl Instance for Chip {
    fn root(&self) -> Entity {
        self.0.root
    }
    fn update(&mut self, ui: &mut Ui, properties: &Properties, frame: &mut Frame) {
        self.0.update(ui, properties, frame);
        let id = self.root();
        let style = Style::resolve(&ui.world, id, "chip", Default::default());
        let hidden = matches!(properties.get("text"),Some(Value::Text(text)) if text.is_empty());
        let color = style
            .background
            .map_or(0, |c| c.resolve(&Colors::resolve(&ui.world, id)));
        let color = if hidden { 0 } else { color };
        let pill = matches!(properties.get("round"), Some(Value::Bool(true)));
        if self.1 != Some((color, pill)) {
            self.1 = Some((color, pill));
            let size = ui.observe_size(id);
            ui.world
                .bind(id, PaintStyle::LAYERS, move |ctx| {
                    let size = ctx.read(size)?.unwrap_or_default();
                    Ok(rounded(
                        size.width,
                        size.height,
                        if pill { 32. } else { 10. },
                        color,
                    ))
                })
                .unwrap();
        }
    }
}

pub fn rounded(w: f32, h: f32, radius: f64, color: u32) -> Arc<[Layer]> {
    if w <= 0. || h <= 0. || color == 0 {
        return Arc::default();
    }
    let shape = Shape::Rounded {
        rect: syna::paint::Rect::new(0., 0., w.into(), h.into()),
        radius: radius.min(f64::from(w.min(h)) * 0.5),
    };
    vec![Layer::Fill {
        shape,
        brush: Brush::Solid(color),
    }]
    .into()
}

// Semantic controls keep their identity when a designer changes the layout hierarchy.
pub trait Parts {
    fn part(&self, key: &str) -> Option<Entity>;
    fn text_entity(&self, key: &str) -> Option<Entity>;
    fn control(&self, ui: &Ui, key: &str) -> Option<(Entity, String)>;
}

impl Parts for syna_declarative::Screen<()> {
    fn control(&self, ui: &Ui, key: &str) -> Option<(Entity, String)> {
        if let Ok(handle) = self.export::<Symbol>(key) {
            let entity = handle.entity;
            let text = &self.instance(handle)?.1.as_ref()?.0;
            return (!text.is_empty()).then(|| (entity, text.clone()));
        }
        let text = ui.world.resolve(self.text_entity(key)?, Label::TEXT)?.value;
        if text.is_empty() {
            return None;
        }
        Some((self.part(key)?, text))
    }
    fn part(&self, key: &str) -> Option<Entity> {
        self.export::<Ink<false>>(key)
            .ok()
            .map(|h| h.entity)
            .or_else(|| self.export::<Symbol>(key).ok().map(|h| h.entity))
            .or_else(|| self.export::<Chip>(key).ok().map(|h| h.entity))
            .or_else(|| self.export::<Ink<true>>(key).ok().map(|h| h.entity))
    }
    fn text_entity(&self, key: &str) -> Option<Entity> {
        if let Ok(handle) = self.export::<Chip>(key) {
            Some(self.instance(handle)?.0.label.0)
        } else {
            self.part(key)
        }
    }
}

pub fn registry(card: bool) -> Arc<Registry<()>> {
    let mut r = Registry::default();
    r.component::<Ink<false>>();
    r.component::<Chip>();
    r.component::<Symbol>();
    r.component::<Ink<true>>();
    if card {
        r.outputs(
            "chat",
            &[
                ("active", Type::Bool),
                ("tagged", Type::Bool),
                ("tag", Type::Text),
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
                ("countWidth", Type::Number),
                ("unread", Type::Bool),
            ],
        );
    } else {
        r.collection(
            "inbox.native",
            &[
                ("id", Type::Id),
                ("label", Type::Text),
                ("origin", Type::Text),
                ("selected", Type::Bool),
                ("count", Type::Text),
            ],
        );
        r.outputs(
            "inbox",
            &[
                ("typing", Type::Bool),
                ("unreadCount", Type::Text),
                ("draftCount", Type::Text),
                ("source", Type::Text),
                ("filter", Type::Text),
                ("all", Type::Bool),
                ("unread", Type::Bool),
                ("drafts", Type::Bool),
            ],
        );
    }
    Arc::new(r)
}

pub fn card(chat: &Chat, active: bool) -> Model {
    Model {
        values: [
            ("chat.active".into(), Expr::Bool(active)),
            ("chat.tagged".into(), Expr::Bool(!chat.tag.is_empty())),
            ("chat.tag".into(), Expr::Text(format!(" {} ", chat.tag))),
            ("chat.initials".into(), Expr::Text(chat.initials.clone())),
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
            (
                "chat.preview".into(),
                Expr::Text(chat.preview.lines().next().unwrap_or_default().into()),
            ),
            ("chat.time".into(), Expr::Text(chat.time.clone())),
            (
                "chat.count".into(),
                Expr::Text(if chat.unread > 99 {
                    "99+".into()
                } else {
                    chat.unread.to_string()
                }),
            ),
            (
                "chat.countWidth".into(),
                Expr::Number(match chat.unread {
                    0..=9 => 22.,
                    10..=99 => 26.,
                    _ => 34.,
                }),
            ),
            ("chat.unread".into(), Expr::Bool(chat.unread > 0)),
        ]
        .into(),
        ..Default::default()
    }
}

pub fn count_label(n: usize) -> Expr {
    Expr::Text(match n {
        0 => String::new(),
        1..=99 => n.to_string(),
        _ => "99+".into(),
    })
}

pub fn header(source: &str, query: &str, folder: usize, counts: [usize; 2]) -> Model {
    Model {
        values: [
            ("inbox.unreadCount".into(), count_label(counts[0])),
            ("inbox.draftCount".into(), count_label(counts[1])),
            (
                "inbox.source".into(),
                Expr::Text(if query.is_empty() {
                    source.into()
                } else {
                    String::new()
                }),
            ),
            (
                "inbox.filter".into(),
                Expr::Text(if query.is_empty() {
                    "Search".into()
                } else {
                    query.into()
                }),
            ),
            ("inbox.typing".into(), Expr::Bool(!query.is_empty())),
            ("inbox.all".into(), Expr::Bool(folder == 0)),
            ("inbox.unread".into(), Expr::Bool(folder == 1)),
            ("inbox.drafts".into(), Expr::Bool(folder == 2)),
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
        let mut sample = Chat {
            target: crate::domain::Conversation {
                session: crate::domain::Session {
                    account: crate::domain::AccountId {
                        adapter: "sample",
                        local: 0,
                    },
                    generation: 0,
                },
                local: 0,
            },
            key: 1,
            offline: false,
            account: crate::model::Identity {
                label: "Account",
                badge: "A",
                tint: "#2870cf",
            },
            name: "Chat".into(),
            initials: "C".into(),
            color: "#2870cf",
            preview: "Message".into(),
            tag: "Group".into(),
            draft: "Draft".into(),
            time: "10:00".into(),
            unread: 1,
        };
        let selected = card(&sample, true);
        sample.draft.clear();
        sample.tag.clear();
        sample.unread = 0;
        vec![selected, card(&sample, false)]
    } else {
        vec![header("", "", 0, [0, 0])]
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
pub const COMPOSER_WELL: &[&str] = &["entryLine", "editor", "well"];
pub const COMPOSER_INPUT: &[&str] = &["entryLine", "editor", "well", "input"];
pub const MESSAGE: &str = "ui/message.syna";

pub fn thread_registry(path: &str) -> Arc<Registry<()>> {
    use Type::{Bool, Number, Text};
    let mut r = Registry::default();
    r.component::<Ink<false>>();
    r.component::<Chip>();
    r.component::<Symbol>();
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
        r.component::<Ink<true>>();
        r.outputs(
            "bar",
            &[
                ("source", Text),
                ("tint", Text),
                ("emoji", Text),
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
                ("color", Text),
                ("quotedAuthor", Text),
                ("thumbnail", Bool),
                ("footer", Bool),
                ("footerHeight", Number),
                ("timeWidth", Number),
                ("quote", Text),
                ("quoted", Bool),
                ("width", Number),
                ("media", Bool),
                ("plain", Bool),
                ("mediaHeight", Number),
            ],
        );
        r.collection(
            "message.reactions",
            &[
                ("id", Type::Id),
                ("emoji", Text),
                ("count", Text),
                ("chosen", Bool),
                ("width", Number),
                ("number", Bool),
                ("face", Bool),
                ("second", Bool),
                ("third", Bool),
            ],
        );
        r.collection(
            "message.tiles",
            &[
                ("id", Type::Id),
                ("width", Number),
                ("height", Number),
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

// Single-line labels clip at their slot. Keep grapheme clusters intact and
// reserve the real width of the ellipsis when the parent is longer.
fn ellipsize(measure: &mut syna::text::Text, text: &str, width: f32) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let mut fits = |s: &str| measure.shaped(s, 13., 1., width).content_widths().1 <= width;
    if fits(text) {
        return text.into();
    }
    let mut lo = 0;
    let mut hi = text.graphemes(true).count();
    while hi > lo + 1 {
        let mid = (lo + hi) / 2;
        if fits(&crate::rich::excerpt(text, mid)) {
            lo = mid
        } else {
            hi = mid
        }
    }
    crate::rich::excerpt(text, lo)
}

pub fn message(
    c: &crate::workflow::Card,
    width: f32,
    previews: &crate::inline::Previews,
    faces: &std::collections::BTreeMap<u64, syna::core::Bitmap>,
    measure: Option<&mut syna::text::Text>,
) -> Model {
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
                ("width".into(), Expr::Number(rect.size.width)),
                ("height".into(), Expr::Number(rect.size.height)),
                ("w".into(), Expr::Number(w)),
                ("h".into(), Expr::Number(h)),
                ("status".into(), Expr::Text(status.into())),
            ]
            .into()
        })
        .collect();
    let detail = c.status();
    let quote = c.reply.as_ref();
    let mut excerpt = quote.map(|q| q.excerpt.clone()).unwrap_or_default();
    if let (Some(q), Some(measure)) = (quote, measure) {
        let max_width = (width - if q.thumbnail { 52. } else { 15. }).max(1.);
        excerpt = ellipsize(measure, &excerpt, max_width);
    }
    let reactions = c
        .reactions
        .iter()
        .enumerate()
        .map(|(i, (_, r))| {
            let peers = r.participants();
            let face = !peers.is_empty() && peers.iter().all(|id| faces.contains_key(id));
            [
                ("id".into(), Expr::Id(i as u64)),
                ("width".into(), Expr::Number(r.width())),
                (
                    "emoji".into(),
                    Expr::Text(crate::rich::excerpt(&r.emoji, 2)),
                ),
                ("count".into(), Expr::Text(r.count.to_string())),
                ("number".into(), Expr::Bool(!face)),
                ("face".into(), Expr::Bool(face)),
                ("second".into(), Expr::Bool(peers.len() > 1)),
                ("third".into(), Expr::Bool(peers.len() > 2)),
                ("chosen".into(), Expr::Bool(r.mine)),
            ]
            .into()
        })
        .collect();
    let footer = c.footer_height(width);
    Model {
        values: [
            ("message.author".into(), Expr::Text(c.author.clone())),
            ("message.body".into(), Expr::Text(c.body.clone())),
            ("message.width".into(), Expr::Number(width + 22.)),
            ("message.plain".into(), Expr::Bool(footer == 0.)),
            ("message.footer".into(), Expr::Bool(footer > 0.)),
            ("message.footerHeight".into(), Expr::Number(footer)),
            (
                "message.timeWidth".into(),
                Expr::Number(c.time_width(width)),
            ),
            ("message.color".into(), Expr::Text(c.author_color().into())),
            ("message.media".into(), Expr::Bool(!c.tiles.is_empty())),
            ("message.detail".into(), Expr::Text(detail)),
            ("message.mine".into(), Expr::Bool(c.mine)),
            ("message.quoted".into(), Expr::Bool(quote.is_some())),
            ("message.quote".into(), Expr::Text(excerpt)),
            (
                "message.quotedAuthor".into(),
                Expr::Text(quote.map(|q| q.author.clone()).unwrap_or_default()),
            ),
            (
                "message.thumbnail".into(),
                Expr::Bool(quote.is_some_and(|q| q.thumbnail)),
            ),
            (
                "message.mediaHeight".into(),
                Expr::Number(c.media_height(width)),
            ),
        ]
        .into(),
        collections: [
            ("message.tiles".into(), tiles),
            ("message.reactions".into(), reactions),
        ]
        .into(),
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
            vec!["source", "hint", "action", "send", "emoji"],
            vec![labels(
                "bar",
                ["source", "hint", "action", "send", "emoji", "tint"].map(|k| {
                    (
                        k,
                        if k == "tint" {
                            "#247ec2".into()
                        } else {
                            "Test".into()
                        },
                    )
                }),
            )],
        )
    } else {
        (
            vec!["body", "author", "status"],
            [false, true]
                .map(|media| {
                    message(
                        &crate::workflow::Card {
                            protected: false,
                            mine: true,
                            key: 1,
                            body: "Test".into(),
                            spans: vec![],
                            actions: vec![],
                            author: "You".into(),
                            detail: "".into(),
                            reply: (!media).then(|| crate::workflow::ReplyPreview {
                                id: 1,
                                author: "Sam".into(),
                                excerpt: "Quote".into(),
                                thumbnail: false,
                            }),
                            reactions: vec![],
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
                        &Default::default(),
                        None,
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
        if path.ends_with(BAR) && screen.entity(COMPOSER_INPUT).is_none() {
            return Err(format!("Missing editor slot in {path}"));
        }
        for key in &keys {
            if screen.part(key).is_none() {
                return Err(format!("Missing {key} in {path}"));
            }
        }
        screen.unmount(&mut ui);
    }
    Ok(())
}
