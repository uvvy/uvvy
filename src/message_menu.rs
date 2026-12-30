//! Context menus retain the session, original native message and album member.
//! Dispatch rechecks the target even when updates arrive between press and release.
use super::*;
use syna::a11y;
use syna_declarative::{Type, syntax::Expr, template::Model};

const QUICK: [&str; 6] = ["👍", "❤️", "🔥", "🥰", "👏", "😁"];

#[derive(Clone, Debug, PartialEq)]
enum Op {
    React(String),
    Reply,
    Photo,
    Reveal,
    Copy,
    Link(String),
    Select,
    Jump(u64),
    Label,
    Forward,
    Picker,
    Recipient(Conversation),
    Back,
    Edit,
    Delete,
}

struct Entry {
    label: String,
    icon: &'static str,
    action: Op,
    line: bool,
}
impl Entry {
    fn new(label: impl Into<String>, icon: &'static str, action: Op, line: bool) -> Self {
        Self {
            label: label.into(),
            icon,
            action,
            line,
        }
    }
    fn height(&self) -> f32 {
        if self.line { 41. } else { 34. }
    }
    fn destructive(&self) -> bool {
        if self.action == Op::Delete {
            return true;
        }
        false
    }
}

struct Context {
    target: Conversation,
    msg: domain::Message,
    row: u64,
    key: u64,
    anchor: [f32; 2],
    entries: Vec<Entry>,
    quick: usize,
    hot: Option<usize>,
    pressed: Option<usize>,
    submenu: bool,
}
impl Context {
    fn entity(&self, screen: &Screen<()>, i: usize) -> Option<Entity> {
        let id = i.to_string();
        if i < self.quick {
            screen.entity(&["quick", "choices", &id])
        } else {
            screen.entity(&[&id, "row", "button"])
        }
    }

    fn model(&self) -> Model {
        let mut reactions = Vec::new();
        let mut actions = Vec::new();
        for (i, item) in self.entries.iter().enumerate() {
            let id = Expr::Id(i as u64);
            let hot = Expr::Bool(self.hot == Some(i));
            if let Op::React(emoji) = &item.action {
                let mine = self
                    .msg
                    .reactions
                    .iter()
                    .any(|r| r.mine && r.emoji == *emoji);
                reactions.push(
                    [
                        ("id".into(), id),
                        ("icon".into(), Expr::Text(emoji.clone())),
                        ("mine".into(), Expr::Bool(mine)),
                        ("hot".into(), hot),
                    ]
                    .into(),
                );
            } else {
                actions.push(
                    [
                        ("id".into(), id),
                        ("title".into(), Expr::Text(item.label.clone())),
                        ("icon".into(), Expr::Text(item.icon.into())),
                        ("hot".into(), hot),
                        ("line".into(), Expr::Bool(item.line)),
                        ("height".into(), Expr::Number(item.height())),
                        ("more".into(), Expr::Bool(item.action == Op::Forward)),
                        ("destructive".into(), Expr::Bool(item.destructive())),
                    ]
                    .into(),
                );
            }
        }
        Model {
            values: [("menu.quick".into(), Expr::Bool(self.quick > 0))].into(),
            collections: [
                ("menu.actions".into(), actions),
                ("menu.reactions".into(), reactions),
            ]
            .into(),
        }
    }
}

pub struct Popup {
    root: Container,
    screen: Screen<()>,
    doc: Document,
    context: Option<Context>,
    recent: Vec<Conversation>,
}

pub fn contains(ui: &Ui, id: Entity, p: [f32; 2]) -> bool {
    ui.accessible_bounds(id).is_some_and(|r| {
        (r.x..r.x + r.size.width).contains(&p[0]) && (r.y..r.y + r.size.height).contains(&p[1])
    })
}

impl Popup {
    pub fn new(ui: &mut Ui, parent: Container) -> Self {
        use Type::{Bool, Id, Number, Text};
        let root = parent.child(ui, Stack::default());
        let mut registry = Registry::default();
        registry.component::<view::Ink<false>>();
        registry.component::<view::Symbol>();
        registry.component::<view::Chip>();
        registry.outputs("menu", &[("quick", Bool)]);
        registry.collection(
            "menu.reactions",
            &[("id", Id), ("icon", Text), ("mine", Bool), ("hot", Bool)],
        );
        registry.collection(
            "menu.actions",
            &[
                ("id", Id),
                ("title", Text),
                ("icon", Text),
                ("line", Bool),
                ("height", Number),
                ("hot", Bool),
                ("more", Bool),
                ("destructive", Bool),
            ],
        );
        Self {
            root,
            screen: Arc::new(registry).screen(root),
            doc: include!(concat!(env!("OUT_DIR"), "/message-menu.rs")),
            context: None,
            recent: vec![],
        }
    }

    pub fn remember(&mut self, room: Conversation) {
        self.context = None;
        self.recent.retain(|id| *id != room);
        self.recent.insert(0, room);
        self.recent.truncate(80);
    }

    pub fn buttons(&self) -> impl Iterator<Item = (Entity, &str)> {
        self.context.iter().flat_map(|ctx| {
            ctx.entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| Some((ctx.entity(&self.screen, i)?, e.label.as_str())))
        })
    }

    pub fn provide(&self, ui: &Ui, window: &mut a11y::Window) -> bool {
        let Some(ctx) = &self.context else {
            return false;
        };
        let buttons = self
            .buttons()
            .map(|(id, label)| ui.accessible_button(id, label, None));
        ui.accessibility(
            window,
            if ctx.submenu {
                "Forward to"
            } else {
                "Message actions"
            },
            buttons,
        );
        true
    }
}

impl Inbox {
    fn menu_valid(&self, ctx: &Context) -> bool {
        self.flow.active == Some(ctx.target)
            && self.flow.search.is_none()
            && self.forward.is_none()
            && self.accounts.store.room(ctx.target).is_some_and(|r| {
                r.messages.get(&ctx.msg.id) == Some(&ctx.msg)
                    && (ctx.quick == 0 || r.access == domain::Access::Member)
            })
            && self.timeline.list.rows().any(|(key, _)| key == ctx.row)
            && self.flow.rooms[&ctx.target].native(ctx.key) == Some(ctx.msg.id)
    }

    pub fn draw_message_menu(&mut self, frame: &mut Frame) {
        if self
            .menu
            .context
            .as_ref()
            .is_some_and(|ctx| !self.menu_valid(ctx))
        {
            self.menu.context = None;
        }
        let popup = &mut self.menu;
        let ui = &mut self.ui;
        let Some(ctx) = &popup.context else {
            timeline::place(ui, popup.root.0, self.size.width + 12., 0., 1., 1.);
            return;
        };
        let w = 248f32.min((self.size.width - 12.).max(1.));
        let h = 12.
            + if ctx.quick > 0 { 40. } else { 0. }
            + ctx.entries[ctx.quick..]
                .iter()
                .map(Entry::height)
                .sum::<f32>();
        let x = ctx.anchor[0].min(self.size.width - w - 6.).max(6.);
        let y = ctx.anchor[1].min(self.size.height - h - 6.).max(6.);
        timeline::place(ui, popup.root.0, x, y, w, h);
        let mut layers = view::rounded(w, h + 3., 13., 0x162e4826).to_vec();
        layers.extend_from_slice(&view::rounded(w, h, 12., 0xffffffff));
        ui.world
            .set(popup.root.0, PaintStyle::LAYERS, layers.into())
            .unwrap();
        popup
            .screen
            .reconcile_with(ui, &popup.doc, &ctx.model())
            .unwrap();
        popup.screen.update(ui, frame).unwrap();
    }

    pub fn context_at(&mut self, p: [f32; 2]) {
        self.menu.context = None;
        if self.flow.active.is_none()
            || p[1] < timeline::TOP
            || p[1] >= self.size.height - timeline::BAR
        {
            return;
        }
        let left = if self.split() {
            self.left_width() + 1.
        } else {
            0.
        };
        let Some(row) = self
            .timeline
            .list
            .key_at([p[0] - left, p[1] - timeline::TOP])
        else {
            return;
        };
        let Some(screen) = self.timeline.cards.get(&row) else {
            return;
        };
        if !screen
            .entity(&["bubble"])
            .is_some_and(|id| contains(&self.ui, id, p))
        {
            return;
        }
        let key = self
            .timeline
            .media_buttons()
            .into_iter()
            .find(|(id, _, _)| contains(&self.ui, *id, p))
            .map_or(row, |(_, k, _)| k);
        self.context_for(row, key, p);
    }

    pub fn context_selected(&mut self) {
        let Some(row) = self.timeline.list.selected() else {
            return;
        };
        let Some(b) = self
            .timeline
            .cards
            .get(&row)
            .and_then(|s| s.entity(&["bubble"]))
            .and_then(|id| self.ui.accessible_bounds(id))
        else {
            return;
        };
        self.context_for(
            row,
            self.timeline.selected_message().unwrap_or(row),
            [b.x + 32., b.y + 22.],
        );
    }

    fn context_for(&mut self, row: u64, key: u64, anchor: [f32; 2]) {
        use domain::Body;
        let Some(target) = self.flow.active else {
            return;
        };
        if self.forward.is_some() || self.flow.search.is_some() {
            return;
        }
        let Some(id) = self.flow.rooms[&target].native(key) else {
            return;
        };
        let Some(room) = self.accounts.store.room(target) else {
            return;
        };
        let Some(msg) = room.messages.get(&id) else {
            return;
        };
        if matches!(
            msg.body,
            Body::Service(_) | Body::Redacted | Body::Encrypted | Body::Unsupported
        ) {
            return;
        }
        let mut entries = vec![];
        let writable = self.writable();
        if writable {
            for emoji in QUICK {
                let undo = msg.reactions.iter().any(|r| r.emoji == emoji && r.mine);
                let label = if undo {
                    "Remove reaction"
                } else {
                    "React with"
                };
                entries.push(Entry::new(
                    format!("{label} {emoji}"),
                    "",
                    Op::React(emoji.into()),
                    false,
                ));
            }
        }
        let quick = entries.len();
        let editing = self
            .live
            .as_ref()
            .and_then(|l| l.editing.as_ref())
            .is_some_and(|(active, _, _)| *active == target);
        if writable && !editing {
            entries.push(Entry::new("Reply", "Reply", Op::Reply, false));
        }
        if let Some(parent) = msg.reply_to
            && room.messages.contains_key(&parent)
        {
            entries.push(Entry::new(
                "Go to original",
                "Back",
                Op::Jump(parent),
                false,
            ));
        }
        if msg.is_photo() {
            entries.push(Entry::new("Open photo", "Photo", Op::Photo, false));
        }
        if matches!(&msg.body,Body::Formatted(r) if r.hidden()) {
            let revealed = self.flow.rooms[&target].revealed.get(&id) == Some(&msg.revision);
            entries.push(Entry::new(
                if revealed {
                    "Hide spoiler"
                } else {
                    "Reveal spoiler"
                },
                "Photo",
                Op::Reveal,
                false,
            ));
        }
        let Some(card) = self.timeline.items.iter().find(|c| c.key == row) else {
            return;
        };
        let text = !card.protected
            && !card.body.is_empty()
            && card
                .tiles
                .iter()
                .find(|t| t.key == key)
                .is_none_or(|t| !t.caption.is_empty());
        if text {
            let selected = self.timeline.selection_range(row).is_some();
            entries.push(Entry::new(
                if selected {
                    "Copy selected text"
                } else {
                    "Copy text"
                },
                "Copy",
                Op::Copy,
                entries.len() > quick,
            ));
        }
        if !card.protected {
            if let Some(meta) = self.finder.metadata.get(&target)
                && let Some(url) = live::message_link(target.session, meta, msg)
            {
                entries.push(Entry::new(
                    "Copy message link",
                    "Copy",
                    Op::Link(url),
                    false,
                ));
            }
            let mut links = card.actions.iter().filter_map(|(range, action)| {
                if let rich::Action::Link(url) = action
                    && card
                        .tiles
                        .iter()
                        .find(|t| t.key == key)
                        .is_none_or(|t| t.caption.contains(&range.start))
                {
                    Some(url)
                } else {
                    None
                }
            });
            if let Some(url) = links.next()
                && links.next().is_none()
            {
                entries.push(Entry::new(
                    "Copy link",
                    "Copy",
                    Op::Link(url.clone()),
                    false,
                ));
            }
        }
        entries.push(Entry::new(
            "Personal labels…",
            "Bookmark",
            Op::Label,
            !text && entries.len() > quick,
        ));
        let can_forward = card_actions::can_forward(target, msg);
        if can_forward {
            entries.push(Entry::new("Forward", "Forward", Op::Forward, true));
        }
        if text {
            entries.push(Entry::new("Select text", "Check", Op::Select, !can_forward));
        }
        if msg.own
            && writable
            && let Some(live) = &self.live
        {
            if live.editing.is_none() && matches!(msg.body, Body::Text(_)) {
                entries.push(Entry::new("Edit", "Pencil", Op::Edit, true));
            }
            entries.push(Entry::new("Delete…", "Delete", Op::Delete, true));
        }
        let msg = msg.clone();
        self.pressed = None;
        self.selecting = false;
        self.timeline.end_drag();
        self.timeline.select_message(key);
        self.focus(Focus::History);
        self.menu.context = Some(Context {
            target,
            msg,
            row,
            key,
            anchor,
            entries,
            quick,
            hot: None,
            pressed: None,
            submenu: false,
        });
    }

    fn recipients(&self, source: Conversation) -> Vec<Entry> {
        let mut entries = vec![
            Entry::new("Back", "Back", Op::Back, false),
            Entry::new("Choose chat…", "Find", Op::Picker, false),
        ];
        let mut groups = [Vec::new(), Vec::new(), Vec::new()];
        for chat in self
            .chats
            .values()
            .filter(|c| c.target.session == source.session && c.target != source)
        {
            let Some(room) = self
                .accounts
                .store
                .room(chat.target)
                .filter(|r| r.access == domain::Access::Member)
            else {
                continue;
            };
            let recent = self.menu.recent.iter().position(|id| *id == chat.target);
            let favorite = self.finder.metadata.get(&chat.target).is_some_and(|meta| {
                meta.flags.split_whitespace().any(|flag| flag == "favorite")
                    || meta
                        .groups
                        .iter()
                        .any(|g| g.eq_ignore_ascii_case("favorites"))
            }) || self
                .finder
                .labels(chat.target, None)
                .split_whitespace()
                .any(|tag| tag.eq_ignore_ascii_case("favorite"));
            let group = if favorite {
                0
            } else if recent.is_some() {
                1
            } else {
                2
            };
            groups[group].push((
                recent,
                std::cmp::Reverse(room.ordered().next_back().map_or(0, |m| m.timestamp)),
                chat.target,
                &chat.name,
            ));
        }
        let max = ((self.size.height - 104.).max(0.) / 41.) as usize;
        for (mut peers, icon) in groups.into_iter().zip(["Bookmark", "Retry", "Chats"]) {
            peers.sort_unstable();
            for (i, (_, _, target, name)) in peers.into_iter().take(5).enumerate() {
                if entries.len() >= max + 2 {
                    return entries;
                }
                entries.push(Entry::new(
                    rich::excerpt(name, 22),
                    icon,
                    Op::Recipient(target),
                    i == 0,
                ));
            }
        }
        entries
    }

    fn perform_menu(&mut self, mut ctx: Context, index: usize, host: &mut HostContext<'_>) {
        if !self.menu_valid(&ctx) {
            return;
        }
        let Some(command) = ctx.entries.get(index).map(|e| e.action.clone()) else {
            return;
        };
        self.timeline.select_message(ctx.key);
        match command {
            Op::React(emoji) => self.card_action(rich::Action::React(emoji)),
            Op::Reply => {
                self.flow.rooms.get_mut(&ctx.target).unwrap().reply = Some(ctx.msg.id);
                self.focus(Focus::Composer);
            }
            Op::Jump(parent) => self.select_message(ctx.target, parent),
            Op::Photo => self.card_action(rich::Action::Photo),
            Op::Reveal => self.card_action(rich::Action::Reveal),
            Op::Link(url) => self.timeline.copied_link = host.clipboard.write(&url),
            Op::Copy | Op::Select => {
                let Some(card) = self
                    .timeline
                    .items
                    .iter()
                    .find(|c| c.key == ctx.row && !c.protected)
                else {
                    return;
                };
                let range = card
                    .tiles
                    .iter()
                    .find(|t| t.key == ctx.key)
                    .map_or(0..card.body.len(), |t| t.caption.clone());
                if command == Op::Select {
                    self.timeline.highlight(ctx.row, range);
                } else {
                    let selected = self
                        .timeline
                        .selection_range(ctx.row)
                        .filter(|s| range.start <= s.start && s.end <= range.end);
                    host.clipboard.write(&card.body[selected.unwrap_or(range)]);
                }
            }
            Op::Label => self.label_message(self.finder.key(ctx.target, Some(&ctx.msg))),
            Op::Forward => {
                ctx.entries = self.recipients(ctx.target);
                ctx.submenu = true;
                ctx.quick = 0;
                ctx.hot = None;
                ctx.pressed = None;
                self.menu.context = Some(ctx);
            }
            Op::Back => self.context_for(ctx.row, ctx.key, ctx.anchor),
            Op::Picker => self.forward_action(),
            Op::Recipient(target) => {
                if target.session == ctx.target.session
                    && let Some(&row) = self.accounts.rows.get(&target)
                    && self
                        .accounts
                        .store
                        .room(target)
                        .is_some_and(|r| r.access == domain::Access::Member)
                {
                    self.forward_action();
                    if self.forward.is_some() {
                        self.open(row);
                    }
                }
            }
            Op::Edit | Op::Delete => self.manage_message(command == Op::Delete),
        }
    }

    pub fn menu_input(&mut self, event: &Event, host: &mut HostContext<'_>) -> bool {
        let Some(mut ctx) = self.menu.context.take() else {
            return false;
        };
        let hit = |p| {
            (0..ctx.entries.len()).find(|&i| {
                ctx.entity(&self.menu.screen, i)
                    .is_some_and(|id| contains(&self.ui, id, p))
            })
        };
        let mut activate = None;
        match event {
            Event::Pointer {
                position, change, ..
            } => match change {
                PointerChange::Move => ctx.hot = hit(*position),
                PointerChange::Down(PointerButton::Primary) => {
                    ctx.pressed = hit(*position);
                    if ctx.pressed.is_none() {
                        return true;
                    }
                }
                PointerChange::Up(PointerButton::Primary) => {
                    let over = hit(*position);
                    if let Some(i) = ctx.pressed.take()
                        && over == Some(i)
                    {
                        activate = Some(i);
                    }
                }
                PointerChange::Down(PointerButton::Secondary) => return false,
                PointerChange::Cancel => return true,
                _ => {}
            },
            Event::Key {
                key: Key::Named(key),
                pressed: true,
                repeat,
                ..
            } => {
                use NamedKey::*;
                let n = ctx.entries.len();
                match key {
                    Escape | ArrowLeft if ctx.submenu => activate = Some(0),
                    Escape => return true,
                    ArrowRight
                        if ctx
                            .hot
                            .is_some_and(|i| ctx.entries[i].action == Op::Forward) =>
                    {
                        activate = ctx.hot
                    }
                    ArrowDown | Tab => ctx.hot = Some(ctx.hot.map_or(ctx.quick, |i| (i + 1) % n)),
                    ArrowUp => ctx.hot = Some(ctx.hot.map_or(n - 1, |i| (i + n - 1) % n)),
                    ArrowLeft | ArrowRight if ctx.quick > 0 => {
                        ctx.hot = Some(
                            (ctx.hot.unwrap_or(ctx.quick - 1)
                                + if *key == ArrowLeft { ctx.quick - 1 } else { 1 })
                                % ctx.quick,
                        )
                    }
                    Enter if !repeat => activate = ctx.hot,
                    _ => {}
                }
            }
            Event::Access(r) if r.action == a11y::Action::Click => {
                activate = (0..ctx.entries.len())
                    .find(|&i| ctx.entity(&self.menu.screen, i) == Some(r.owner));
            }
            Event::Scroll(_)
            | Event::Viewport(_)
            | Event::Focus(false)
            | Event::CloseRequested
            | Event::Closing => return false,
            Event::Presented(_) | Event::Occluded(_) | Event::Focus(true) => {
                self.menu.context = Some(ctx);
                return false;
            }
            _ => {}
        }
        if let Some(i) = activate {
            self.perform_menu(ctx, i, host)
        } else {
            self.menu.context = Some(ctx);
        }
        true
    }
}
