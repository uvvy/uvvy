use super::*;
use syna_declarative::Type;
use syna_text_field::{MountedField, TextField};

const TOP: f32 = 181.;
const BUTTONS: [&str; 8] = [
    "scope", "sources", "close", "clear", "save", "label", "manage", "more",
];

pub(crate) struct Panel {
    veil: Container,
    input: Container,
    root: Container,
    top: Container,
    registry: Arc<Registry<()>>,
    chrome: Screen<()>,
    doc: Document,
    template: Document,
    pub list: KeyedList,
    pub field: MountedField,
    cards: BTreeMap<u64, Screen<()>>,
    pub pressed: Option<Entity>,
    pub selecting: bool,
    pub offset: [f32; 2],
}

impl Panel {
    pub fn new(ui: &mut Ui, shell: Container) -> Option<Self> {
        let veil = shell.child(ui, Absolute::default());
        fill(ui, veil.0, 0x040a15bb);
        let root = veil.child(ui, Absolute::default());
        fill(ui, root.0, 0x162338ff);
        let top = root.child(ui, Stack::default());
        let mut r = Registry::<()>::default();
        r.component::<view::Ink<false>>();
        r.component::<view::Chip>();
        r.outputs(
            "find",
            &[
                "scope", "sources", "close", "status", "save", "label", "manage", "more",
            ]
            .map(|s| (s, Type::Text)),
        );
        let chrome = Arc::new(r).screen(top);
        let mut r = Registry::<()>::default();
        r.component::<view::Ink<false>>();
        r.component::<view::Ink<true>>();
        r.outputs(
            "hit",
            &[
                ("title", Type::Text),
                ("detail", Type::Text),
                ("account", Type::Bool),
                ("badge", Type::Text),
                ("tint", Type::Text),
            ],
        );
        let registry = Arc::new(r);
        let input = root.child(ui, Stack::default());
        fill(ui, input.0, 0x0d1728ff);
        let field = TextField::mount(
            ui,
            root,
            tr!("Search"),
            "",
            syna::edit::Lines::Single,
            Size {
                width: 200.,
                height: 38.,
            },
        )?;
        ui.world
            .set(field.root(), Theme::PANEL, 0x0d1728ff)
            .unwrap();
        ui.world.set(field.root(), Theme::TEXT, 0xf5f8ffff).unwrap();
        let list = KeyedList::new(ui);
        ui.world.attach(root.0, list.root.0).unwrap();
        Some(Self {
            veil,
            input,
            root,
            top,
            chrome,
            registry,
            doc: include!(concat!(env!("OUT_DIR"), "/search.rs")),
            template: include!(concat!(env!("OUT_DIR"), "/search-hit.rs")),
            list,
            field,
            cards: BTreeMap::new(),
            pressed: None,
            selecting: false,
            offset: [0., 0.],
        })
    }
    pub fn unmount(self, ui: &mut Ui) {
        for screen in self.cards.into_values() {
            screen.unmount(ui);
        }
        self.field.unmount(ui);
        self.chrome.unmount(ui);
        ui.world.despawn(self.veil.0);
    }
    pub fn draw(&mut self, ui: &mut Ui, frame: &mut Frame, size: Size, f: &Finder) {
        let w = size.width.min(680.);
        let h = size.height.min(720.);
        let x = (size.width - w) / 2.;
        let y = (size.height - h) / 2.;
        self.offset = [x, y + TOP];
        timeline::place(ui, self.veil.0, 0., 0., size.width, size.height);
        timeline::place(ui, self.root.0, x, y, w, h);
        timeline::place(ui, self.top.0, 0., 0., w, TOP);
        let fw = (w - 125.).max(1.);
        timeline::place(ui, self.input.0, 14., 54., fw + 20., 38.);
        timeline::place(ui, self.field.root(), 24., 63., fw, 22.);
        self.field.update(
            ui,
            Size {
                width: fw,
                height: 22.,
            },
        );
        let height = (h - TOP).max(0.);
        timeline::place(ui, self.list.root.0, 0., TOP, w, height);
        self.list
            .resize_window(Size { width: w, height }, ListAnchor::Leading);
        let editing = f.editing();
        let main = matches!(f.mode, Mode::Results);
        let selected = self.list.selected();
        let hit = selected.and_then(|k| f.rows.get(&k));
        let can_label = hit.is_some_and(|h| h.label_key.is_some());
        let media = matches!(f.scope, Emoji | Stickers | Gifs);
        let status = f.status();
        let values = view::labels(
            "find",
            [
                ("scope", format!("{}  ▾", f.scope.title())),
                (
                    "sources",
                    if main && f.scope != Saved {
                        "Sources"
                    } else {
                        ""
                    }
                    .into(),
                ),
                ("close", if main { "Close" } else { "Back" }.into()),
                ("status", status),
                (
                    "save",
                    if !main {
                        ""
                    } else if f.scope == Saved {
                        "Remove"
                    } else {
                        "Save"
                    }
                    .into(),
                ),
                (
                    "label",
                    if !main {
                        ""
                    } else if media {
                        "★"
                    } else if can_label {
                        "Label"
                    } else {
                        ""
                    }
                    .into(),
                ),
                (
                    "manage",
                    if main && f.scope == Folders {
                        "Manage"
                    } else if main && f.scope != Saved {
                        "Filters"
                    } else {
                        ""
                    }
                    .into(),
                ),
                (
                    "more",
                    if editing {
                        "Apply"
                    } else if main && f.scope == History {
                        "Older"
                    } else {
                        "Select"
                    }
                    .into(),
                ),
            ],
        );
        self.chrome.reconcile_with(ui, &self.doc, &values).unwrap();
        self.chrome.update(ui, frame).unwrap();
        let retained: BTreeSet<_> = self.list.rows().map(|(k, _)| k).collect();
        for (_, s) in self.cards.extract_if(.., |key, _| !retained.contains(key)) {
            s.unmount(ui);
        }
        self.list.reconcile(ui, |ui, key| {
            let row = ui.container(Stack::default());
            self.cards.insert(key, self.registry.screen(row));
            row
        });
        for (key, row) in self.list.rows() {
            fill(
                ui,
                row,
                if Some(key) == selected {
                    0x29435aff
                } else {
                    BASE
                },
            );
            let hit = &f.rows[&key];
            let screen = self.cards.get_mut(&key).unwrap();
            let mut model = view::labels(
                "hit",
                [
                    ("title", hit.title.lines().next().unwrap_or("").into()),
                    ("detail", hit.detail.clone()),
                    ("badge", hit.origin.map_or("", |o| o.badge).into()),
                    ("tint", hit.origin.map_or("#536278", |o| o.tint).into()),
                ],
            );
            model.values.insert(
                "hit.account".into(),
                syna_declarative::syntax::Expr::Bool(hit.origin.is_some()),
            );
            screen.reconcile_with(ui, &self.template, &model).unwrap();
            screen.update(ui, frame).unwrap();
        }
    }
    pub fn buttons<'a>(
        &'a self,
        ui: &'a Ui,
    ) -> impl Iterator<Item = (Entity, &'static str, String)> + 'a {
        BUTTONS.into_iter().filter_map(|key| {
            let e = self.chrome.entity(&[key])?;
            let text = ui.world.resolve(e, Label::TEXT)?.value;
            (!text.is_empty()).then_some((e, key, text))
        })
    }
}

impl Finder {
    fn status(&self) -> String {
        if self.save_failed {
            return "Local changes unsaved · Check disk access and edit again".into();
        }
        if !self.note.is_empty() {
            return self.note.clone();
        }
        match &self.mode {
            Mode::Filters => return "Insert a filter · Combine filters with spaces".into(),
            Mode::Scopes => return "Choose a collection · Enter to open".into(),
            Mode::Sources if self.rows.is_empty() => {
                return "No available sources for this scope".into();
            }
            Mode::Sources => {
                return "Select one source to request results. Typing always stays local.".into();
            }
            Mode::Label(_) => {
                return "Personal labels · Separate with spaces. Clear to remove.".into();
            }
            Mode::Save => return "Name this local filter · Reuse a name to replace it".into(),
            Mode::Manage => return "Native folders · Choose an action".into(),
            #[cfg(feature = "live")]
            Mode::Create(..) | Mode::Rename(..) => {
                return "Telegram folder name · Apply changes on this account".into();
            }
            Mode::Results => {}
        }
        let count = self.rows.len();
        let what = if count == 0 {
            "No matches".into()
        } else {
            format!("{count} results")
        };
        let coverage = if self.sources.is_empty() {
            "Local · loaded only"
        } else {
            "Local + selected sources · partial"
        };
        let progress = if self.sources.values().any(|s| s.pending) {
            " · Loading…"
        } else if self.sources.values().any(|s| s.error.is_some()) {
            " · Retry in Sources"
        } else if self.sources.values().any(|s| !s.next.is_empty()) {
            " · More in Sources"
        } else {
            ""
        };
        format!("{what} · {coverage}{progress}")
    }
    pub fn provide(&self, ui: &Ui, window: &mut a11y::Window) {
        let p = self.panel.as_ref().unwrap();
        let state = p.list.semantics(|key| {
            let row = &self.rows[&key];
            format!("{}, {}", row.title, row.detail)
        });
        let mut trees =
            vec![
                p.list
                    .accessibility(ui, state, &self.status(), "Result", "results", None),
            ];
        if let Some(field) = p.field.accessibility(ui) {
            trees.push(field);
        }
        for (e, _, name) in p.buttons(ui) {
            trees.push(ui.accessible_button(e, name, None));
        }
        ui.accessibility(window, "Search", trees);
    }
}
