use super::*;
use syna::a11y;
use syna_declarative::Type;

pub(super) struct Panel {
    root: Container,
    pub(super) screen: Screen<()>,
    doc: Document,
    pub(super) confirm: Option<Request>,
    press: Option<Entity>,
}

const BUTTONS: [&str; 8] = [
    "previous",
    "next",
    "submit",
    "alternate",
    "third",
    "cancel",
    "close",
    "stop",
];
impl Panel {
    pub fn new(ui: &mut Ui, parent: Container) -> std::result::Result<Self, String> {
        let root = parent.child(ui, Stack::default());
        fill(ui, root.0, 0xffffffff);
        let mut r = Registry::<()>::default();
        r.component::<view::Ink<false>>();
        r.component::<view::Chip>();
        r.outputs(
            "login",
            &[
                "name",
                "status",
                "value",
                "submit",
                "alternate",
                "third",
                "cancel",
                "help",
                "scan",
                "stop",
            ]
            .map(|s| (s, Type::Text)),
        );
        r.outputs("login", &[("scanning", Type::Bool)]);
        let screen = Arc::new(r).screen(root);
        let doc = include!(concat!(env!("OUT_DIR"), "/accounts.rs"));
        Ok(Self {
            root,
            screen,
            doc,
            confirm: None,
            press: None,
        })
    }
    fn hit(&self, ui: &Ui, p: [f32; 2]) -> Option<Entity> {
        BUTTONS
            .iter()
            .filter_map(|k| self.screen.control(ui, k).map(|(id, _)| id))
            .find(|&e| {
                ui.accessible_bounds(e).is_some_and(|r| {
                    p[0] >= r.x
                        && p[1] >= r.y
                        && p[0] < r.x + r.size.width
                        && p[1] < r.y + r.size.height
                })
            })
    }
}
struct Page {
    status: &'static str,
    help: &'static str,
    value: String,
    choices: [&'static str; 3],
    cancel: &'static str,
    scan: Option<Arc<[syna::paint::Layer]>>,
}
impl Live {
    fn page(&self) -> Page {
        let account = ACCOUNTS[self.slot];
        let link = self.links.get(&account);
        let mut page = Page {
            status: link
                .map(|l| l.status)
                .or_else(|| self.status.get(&account).copied())
                .unwrap_or(""),
            help: "Use ← and → to switch accounts. F9 opens this panel from the inbox.",
            value: String::new(),
            choices: [""; 3],
            cancel: "Cancel",
            scan: None,
        };
        match self.prompts.get(&account) {
            Some(Prompt::Input(p)) => {
                page.status = p.label;
                page.help = p.help;
                if self.open {
                    page.value = if p.hidden {
                        "•".repeat(p.value.chars().count().min(24))
                    } else {
                        p.value
                            .chars()
                            .rev()
                            .take(35)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect()
                    };
                    page.value.push('│');
                }
                page.choices[0] = "Continue";
            }
            Some(Prompt::Methods { methods, .. }) => {
                page.status = "Choose how to sign in to Matrix";
                page.help = "Choose a button or press 1, 2 or 3 in the order shown. Browser and single sign-on open your browser. Password signs in here.";
                for (button, method) in page.choices.iter_mut().zip(methods) {
                    *button = method.label();
                }
            }
            Some(Prompt::Scan(layers)) => {
                page.status = "Scan with Telegram on your phone";
                page.help = "";
                page.cancel = "";
                if self.open {
                    page.scan = Some(layers.clone());
                }
            }
            None if self.panel.confirm.is_some() => {
                page.status = if matches!(self.panel.confirm, Some(Request::Logout)) {
                    "Sign out and forget this account on this device?"
                } else {
                    "Delete the selected message for everyone?"
                };
                page.choices[0] = "Confirm";
                page.cancel = "Go back";
            }
            None if link.is_some_and(|l| l.ready) => {
                page.choices[0] = "Inbox";
                page.cancel = "Sign out";
                page.help = if account.adapter == "matrix" {
                    "F6 disconnects. F10 recovers keys. F11 verifies this device."
                } else {
                    "F6 disconnects. Ctrl+E edits your selected text. Ctrl+D deletes it."
                };
            }
            None if link.is_none() => {
                page.cancel = "";
                if account.adapter == "telegram" {
                    if let Some(problem) = self.telegram_setup {
                        page.status = problem;
                        page.help = "";
                    } else {
                        if page.status.is_empty() {
                            page.status = "Sign in with Telegram on your phone or use your phone number. Saved sessions reopen automatically.";
                        }
                        page.choices = ["QR code", "Phone number", ""];
                        page.help = "Press 1 for QR or 2 for phone. QR sign-in uses Settings → Devices → Link Desktop Device in Telegram.";
                    }
                } else {
                    if page.status.is_empty() {
                        page.status = "Sign in to your Matrix account or reopen the saved session for this slot.";
                    }
                    page.choices[0] = "Add / restore";
                    page.help = "Use your Matrix ID, for example @alice:matrix.org. Uvvy will show the sign-in methods your server supports.";
                }
            }
            _ => {}
        }
        page
    }

    pub fn draw(&mut self, ui: &mut Ui, frame: &mut Frame, size: Size) {
        let w = size.width.min(490.);
        timeline::place(
            ui,
            self.panel.root.0,
            if self.open {
                (size.width - w) / 2.
            } else {
                size.width
            },
            ((size.height - 380.) / 2.).max(0.),
            w,
            380.,
        );
        let page = self.page();
        let [submit, alternate, third] = page.choices;
        let (scan, stop) = if page.scan.is_some() {
            (
                "Settings → Devices → Link Desktop Device.\n\nKeep this code private.",
                "Cancel",
            )
        } else {
            ("", "")
        };
        let mut model = view::labels(
            "login",
            [
                ("name", identity(ACCOUNTS[self.slot]).label.into()),
                ("status", page.status.into()),
                ("value", page.value),
                ("submit", submit.into()),
                ("alternate", alternate.into()),
                ("third", third.into()),
                ("cancel", page.cancel.into()),
                ("help", page.help.into()),
                ("scan", scan.into()),
                ("stop", stop.into()),
            ],
        );
        model.values.insert(
            "login.scanning".into(),
            syna_declarative::syntax::Expr::Bool(page.scan.is_some()),
        );
        self.panel
            .screen
            .reconcile_with(ui, &self.panel.doc, &model)
            .unwrap();
        self.panel.screen.update(ui, frame).unwrap();
        if let (Some(code), Some(layers)) = (
            self.panel.screen.entity(&["verification", "code"]),
            page.scan,
        ) {
            ui.world.set(code, PaintStyle::LAYERS, layers).unwrap();
        }
    }

    pub fn provide(&self, ui: &Ui, window: &mut a11y::Window) {
        let page = self.page();
        let trees = BUTTONS.iter().filter_map(|key| {
            let owner = self.panel.screen.part(key)?;
            let label = match *key {
                "previous" => "Previous account",
                "next" => "Next account",
                "close" => "Back to inbox",
                "submit" => page.choices[0],
                "alternate" => page.choices[1],
                "third" => page.choices[2],
                "cancel" => page.cancel,
                "stop" if page.scan.is_some() => "Cancel",
                _ => return None,
            };
            (!label.is_empty()).then(|| ui.accessible_button(owner, label, None))
        });
        let title = format!(
            "{} · {} {}",
            identity(ACCOUNTS[self.slot]).label,
            page.status,
            page.help
        );
        ui.accessibility(window, &title, trees);
    }
}

impl Inbox {
    pub fn enable_live(&mut self) -> std::result::Result<(), String> {
        self.live = Some(Live::new(&mut self.ui, self.root)?);
        self.accounts = domain::Accounts::default();
        self.chats.clear();
        self.rebuild(false);
        self.resize(DESKTOP);
        Ok(())
    }

    pub(super) fn panel_action(&mut self, key: &str) {
        let live = self.live.as_mut().unwrap();
        let account = ACCOUNTS[live.slot];
        let link = live.links.get(&account);
        let index = match key {
            "alternate" => 1,
            "third" => 2,
            _ => 0,
        };
        if matches!(key, "submit" | "alternate" | "third") && live.page().choices[index].is_empty()
        {
            return;
        }
        if key == "cancel" && live.page().cancel.is_empty() {
            return;
        }
        if key == "stop" && !matches!(live.prompts.get(&account), Some(Prompt::Scan(_))) {
            return;
        }
        match key {
            "previous" | "next" => {
                live.panel.confirm = None;
                live.slot = (live.slot + if key == "next" { 1 } else { ACCOUNTS.len() - 1 })
                    % ACCOUNTS.len();
            }
            "close" => {
                live.open = false;
                live.panel.confirm = None;
            }
            "cancel" if live.panel.confirm.is_some() => live.panel.confirm = None,
            "cancel" if link.is_some_and(|l| l.ready) && !live.prompts.contains_key(&account) => {
                live.panel.confirm = Some(Request::Logout)
            }
            "cancel" if link.is_some_and(|l| l.ready) => {
                live.prompts.remove(&account);
            }
            "cancel" | "disconnect" | "stop" => {
                live.panel.confirm = None;
                live.prompts.remove(&account);
                if let Some(link) = live.links.get_mut(&account) {
                    if let Some(stop) = link.cancel.take() {
                        let _ = stop.send(());
                    }
                    link.status = "Cancelling…";
                }
            }
            "submit" | "alternate" | "third" => {
                if let Some(prompt) = live.prompts.remove(&account) {
                    match prompt {
                        Prompt::Input(p) => {
                            let _ = p.answer.send(p.value);
                        }
                        Prompt::Methods { methods, answer } => {
                            let _ = answer.send(methods[index]);
                        }
                        Prompt::Scan(_) => unreachable!(),
                    }
                    if let Some(link) = live.links.get_mut(&account) {
                        link.status = "Checking…";
                    }
                } else if let Some(op) = live.panel.confirm.take() {
                    if let Some(link) = link {
                        live.command(link.session, op);
                    }
                } else if let Some(link) = link {
                    if link.ready {
                        live.open = false;
                    }
                } else if let Some(address) = self.address.clone() {
                    let method = if index == 1 {
                        telegram::Login::Phone
                    } else {
                        telegram::Login::Qr
                    };
                    let id = live.start(account, address, method);
                    self.accounts.store.attach(id);
                }
            }
            "recover" | "verify" if account.adapter == "matrix" => {
                if let Some(link) = link {
                    live.command(
                        link.session,
                        if key == "verify" {
                            Request::Verify
                        } else {
                            Request::Recover
                        },
                    );
                }
            }
            _ => {}
        }
    }

    pub fn live_event(&mut self, event: &Event, host: &mut HostContext<'_>) -> bool {
        let Some(live) = &mut self.live else {
            return false;
        };
        if matches!(event, Event::Closing | Event::CloseRequested) {
            live.shutdown();
            return false;
        }
        if matches!(
            event,
            Event::Viewport(_) | Event::Focus(_) | Event::Presented(_) | Event::Occluded(_)
        ) {
            return false;
        }
        if let Event::Key {
            key: Key::Named(NamedKey::F9),
            pressed: true,
            repeat: false,
            ..
        } = event
        {
            live.open = !live.open;
            live.panel.confirm = None;
            return true;
        }
        if !live.open {
            if let Event::Key {
                key: Key::Character(letter),
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } = event
                && (modifiers.control || modifiers.meta)
                && matches!(letter.as_str(), "d" | "e")
            {
                self.manage_message(letter == "d");
                return true;
            }
            if matches!(
                event,
                Event::Key {
                    key: Key::Named(NamedKey::F7 | NamedKey::F8),
                    ..
                }
            ) {
                return true;
            }
            return false;
        }
        let account = ACCOUNTS[live.slot];
        let scanning = matches!(live.prompts.get(&account), Some(Prompt::Scan(_)));
        let prompting = live.prompts.contains_key(&account);
        let choosing = matches!(live.prompts.get(&account), Some(Prompt::Methods { .. }))
            || (account.adapter == "telegram"
                && live.telegram_setup.is_none()
                && !live.links.contains_key(&account));
        let prompt = live.prompts.get_mut(&account).and_then(Prompt::input);
        let mut target = None;
        let action = match event {
            Event::Pointer {
                position, change, ..
            } => {
                let hit = live.panel.hit(&self.ui, *position);
                if matches!(change, PointerChange::Down(PointerButton::Primary)) {
                    live.panel.press = hit;
                }
                if matches!(change, PointerChange::Up(PointerButton::Primary))
                    && live.panel.press.take() == hit
                {
                    target = hit;
                }
                None
            }
            Event::Access(r) if r.action == a11y::Action::Click => {
                target = Some(r.owner);
                None
            }
            Event::Key {
                key: Key::Named(k),
                pressed: true,
                repeat: false,
                ..
            } => match k {
                NamedKey::ArrowRight | NamedKey::Tab => Some("next"),
                NamedKey::ArrowLeft => Some("previous"),
                NamedKey::F6 => Some("disconnect"),
                NamedKey::F10 => Some("recover"),
                NamedKey::F11 => Some("verify"),
                NamedKey::Enter => Some("submit"),
                NamedKey::Escape if scanning => Some("stop"),
                NamedKey::Escape
                    if prompting
                        || live.panel.confirm.is_some()
                        || live.links.get(&account).is_some_and(|l| !l.ready) =>
                {
                    Some("cancel")
                }
                NamedKey::Escape => Some("close"),
                NamedKey::Backspace => {
                    if let Some(p) = prompt {
                        p.value.pop();
                    }
                    None
                }
                NamedKey::Space => {
                    if let Some(p) = prompt {
                        p.value.push(' ');
                    }
                    None
                }
                _ => None,
            },
            Event::Key {
                key: Key::Character(c),
                text,
                modifiers,
                pressed: true,
                ..
            } => {
                if choosing && !modifiers.control && !modifiers.meta {
                    match c.as_str() {
                        "1" => Some("submit"),
                        "2" => Some("alternate"),
                        "3" => Some("third"),
                        _ => None,
                    }
                } else {
                    if let Some(p) = prompt {
                        let data = if modifiers.control || modifiers.meta {
                            if c == "v" {
                                host.clipboard.read()
                            } else {
                                None
                            }
                        } else {
                            text.clone()
                        };
                        if let Some(value) = data
                            && p.value.len() + value.len() <= 4096
                        {
                            p.value.push_str(value.trim_end_matches(['\r', '\n']));
                        }
                    }
                    None
                }
            }
            Event::Commit(s) => {
                if let Some(p) = prompt
                    && p.value.len() + s.len() <= 4096
                {
                    p.value.push_str(s);
                }
                None
            }
            _ => None,
        };
        let action = action.or_else(|| {
            target.and_then(|id| {
                BUTTONS
                    .into_iter()
                    .find(|k| live.panel.screen.part(k) == Some(id))
            })
        });
        if let Some(key) = action {
            self.panel_action(key);
        }
        true
    }

    pub(crate) fn manage_message(&mut self, delete: bool) {
        let Some(target) = self.flow.active else {
            return;
        };
        if self.flow.search.is_some() {
            return;
        }
        let state = self.flow.rooms.get_mut(&target).unwrap();
        let Some(id) = self
            .timeline
            .selected_message()
            .and_then(|k| state.native(k))
        else {
            return;
        };
        let Some(message) = self
            .accounts
            .store
            .room(target)
            .and_then(|room| room.messages.get(&id))
        else {
            return;
        };
        if !message.own {
            return;
        }
        let live = self.live.as_mut().unwrap();
        if delete {
            live.slot = ACCOUNTS
                .iter()
                .position(|a| *a == target.session.account)
                .unwrap();
            live.panel.confirm = Some(Request::Delete {
                room: target.local,
                id,
            });
            live.open = true;
        } else if let domain::Body::Text(body) = &message.body
            && live.editing.is_none()
        {
            live.editing = Some((target, id, std::mem::take(&mut state.draft)));
            state.draft = body.clone();
            self.timeline.field.set_text(&mut self.ui, body);
            self.focus(Focus::Composer);
        }
    }

    pub fn save_live_edit(&mut self, id: Conversation) -> bool {
        let Some(live) = &mut self.live else {
            return false;
        };
        let Some((target, key, draft)) = live.editing.take() else {
            return false;
        };
        if id != target {
            live.editing = Some((target, key, draft));
            return false;
        }
        let state = self.flow.rooms.get_mut(&id).unwrap();
        if state.draft.trim().is_empty()
            || !live.command(
                id.session,
                Request::Edit {
                    room: id.local,
                    id: key,
                    text: state.draft.clone(),
                },
            )
        {
            live.editing = Some((target, key, draft));
            return true;
        }
        state.draft = draft;
        self.timeline.field.set_text(&mut self.ui, &state.draft);
        self.sync_card(id);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_telegram_settings_show_only_the_configuration_hint() {
        let mut app = Inbox::new().unwrap();
        app.enable_live().unwrap();
        let live = app.live.as_mut().unwrap();
        live.telegram_setup = Some(telegram::SETUP);
        let page = live.page();
        assert_eq!(page.status, "Configure Telegram app ID");
        assert_eq!(page.choices, [""; 3]);
        assert!(page.cancel.is_empty() && page.help.is_empty());
        app.panel_action("submit");
        app.panel_action("alternate");
        assert_eq!(app.live.as_ref().unwrap().slot, 0);
        app.panel_action("next");
        assert_eq!(app.live.as_ref().unwrap().slot, 1);
    }
}
