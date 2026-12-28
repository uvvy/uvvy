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
struct Ink<const DISC: bool> {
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

pub fn registry(card: bool) -> Arc<Registry<()>> {
    let mut r = Registry::default();
    r.component::<Ink<false>>();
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
                ("time", Type::Text),
                ("count", Type::Text),
                ("unread", Type::Bool),
            ],
        );
    } else {
        r.outputs(
            "inbox",
            &[
                ("source", Type::Text),
                ("filter", Type::Text),
                ("total", Type::Text),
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

pub fn header(source: &str, query: &str, count: usize) -> Model {
    let filter = if query.is_empty() {
        "Type to filter chats".into()
    } else {
        format!("Search   {query}")
    };
    Model {
        values: [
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
    validate(&doc, path.ends_with(CARD))?;
    Ok(doc)
}

pub fn validate(doc: &Document, is_card: bool) -> Result<(), String> {
    // Preflight both branches away from the live window, including rows off screen.
    let mut ui = Ui::default();
    let parent = ui.column();

    let registry = registry(is_card);
    let samples = if is_card {
        let chats = crate::fixtures::sample_chats().take(3).collect::<Vec<_>>();
        vec![card(&chats[0]), card(&chats[2])]
    } else {
        vec![header("", "", 0)]
    };
    for model in samples {
        registry
            .mount_with(&mut ui, parent, doc, &model)
            .map_err(|e| e.to_string())?
            .unmount(&mut ui);
    }
    Ok(())
}
