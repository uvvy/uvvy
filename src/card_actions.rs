use super::*;
use rich::{Action, Mark, Reaction};
use syna::{
    core::Decorations,
    text::{Caret, FaceStyle, Shaped, StyledRange},
};
use workflow::Card;

impl Card {
    pub fn shape(&self, measure: &mut Text, width: f32) -> (Shaped, Vec<StyledRange>) {
        let styles: Vec<_> = self
            .spans
            .iter()
            .filter_map(|s| {
                let style = match s.mark {
                    Mark::Strong => FaceStyle::Strong,
                    Mark::Emphasis => FaceStyle::Emphasis,
                    Mark::Code => FaceStyle::Monospace,
                    _ => return None,
                };
                Some(StyledRange {
                    range: s.range.clone(),
                    style,
                })
            })
            .collect();
        let shape = measure.styled(&self.body, 14., 1., width, &styles);
        (shape, styles)
    }

    pub fn decorate(
        &self,
        ui: &mut Ui,
        entity: Entity,
        shape: Shaped,
        styles: Vec<StyledRange>,
        selection: Option<&Selection>,
    ) {
        ui.world.set(entity, TextStyle::SPANS, styles).unwrap();
        let mut decorations = Decorations::default();
        for span in &self.spans {
            let (factor, color) = match span.mark {
                Mark::Strike => (0.53, 0x52636cff),
                Mark::Underline | Mark::Link(_) => (0.9, 0x199de0ff),
                Mark::Code => (0., 0xe4e9efff),
                _ => continue,
            };
            for mut rect in shape.selection(Caret::at(span.range.start), Caret::at(span.range.end))
            {
                if factor > 0. {
                    rect.y += rect.size.height * factor;
                    rect.size.height = 1.5;
                }
                decorations.marks.push((rect, color));
            }
        }
        for (range, action) in &self.actions {
            let color = match action {
                Action::Vote(_) if self.body[range.clone()].starts_with('●') => 0xb8edcfff,
                Action::Vote(_) => 0xd6edffff,
                Action::Reveal | Action::React(_) => 0xd6edffff,
                _ => continue,
            };
            for mut rect in shape.selection(Caret::at(range.start), Caret::at(range.end)) {
                rect.size.height -= 1.;
                decorations.marks.push((rect, color));
            }
        }
        if let Some(s) = selection.filter(|s| s.key == self.key) {
            for rect in shape.selection(s.anchor, s.focus) {
                decorations.marks.push((rect, 0x9ed4fcff));
            }
        }
        ui.world
            .set(entity, TextStyle::DECORATIONS, decorations)
            .unwrap();
    }
}

pub struct Selection {
    pub key: u64,
    pub anchor: Caret,
    focus: Caret,
    dragging: bool,
    action: Option<Action>,
}

impl timeline::Timeline {
    pub fn end_drag(&mut self) {
        if let Some(s) = &mut self.selection {
            s.dragging = false;
            s.action = None;
        }
    }

    pub fn select_text(&mut self, point: [f32; 2], down: bool, up: bool) -> Option<Action> {
        if down {
            self.selection = None;
            self.member = None;
            self.dirty = true;
        }
        let key = if down {
            self.list.key_at(point)?
        } else {
            self.selection.as_ref().filter(|s| s.dragging)?.key
        };
        let item = self.items.iter().find(|c| c.key == key)?;
        let width = self.geometry[&key].width;
        let top = self.list.row_top(key)? as f32 + item.body_top(width);
        let x = point[0]
            - if item.mine {
                self.size.width - 27. - width
            } else {
                27.
            };
        let y = point[1] - top;
        let row_y = point[1] - self.list.row_top(key)? as f32;
        if let Some((_, tile)) = item.tiles.iter().enumerate().find(|(index, _)| {
            let rect = item.tile_rect(*index, width);
            (rect.x..rect.x + rect.size.width).contains(&(x + 11.))
                && (rect.y..rect.y + rect.size.height).contains(&row_y)
        }) {
            if down {
                self.member = Some(tile.key);
                self.selection = Some(Selection {
                    key,
                    anchor: Caret::at(0),
                    focus: Caret::at(0),
                    dragging: true,
                    action: Some(Action::Photo),
                });
            }
            if up
                && self.member == Some(tile.key)
                && self
                    .selection
                    .as_ref()
                    .is_some_and(|s| s.action == Some(Action::Photo))
            {
                self.selection = None;
                return Some(Action::Photo);
            }
            if up {
                self.end_drag();
            }
            return None;
        }
        let (shape, _) = item.shape(&mut self.measure, width);
        if down && (x < 0. || x >= width || y < 0. || y >= shape.paragraph.size.height) {
            return None;
        }
        let hit = shape.hit(x, y);
        if down {
            self.member = item
                .tiles
                .iter()
                .find(|t| t.caption.contains(&hit.byte))
                .map(|t| t.key);
        }
        let action = || {
            item.actions
                .iter()
                .find(|(range, _)| {
                    shape
                        .selection(Caret::at(range.start), Caret::at(range.end))
                        .iter()
                        .any(|r| {
                            x >= r.x
                                && x < r.x + r.size.width
                                && y >= r.y
                                && y < r.y + r.size.height
                        })
                })
                .map(|(_, a)| a.clone())
        };
        self.dirty = true;
        if down {
            self.selection = Some(Selection {
                key,
                anchor: hit,
                focus: hit,
                dragging: true,
                action: action(),
            });
        } else if let Some(s) = self.selection.as_mut() {
            s.focus = hit;
            if up {
                s.dragging = false;
                if s.anchor.byte == s.focus.byte && s.action == action() {
                    return s.action.take();
                }
            }
        }
        None
    }

    pub fn selection_range(&self, key: u64) -> Option<std::ops::Range<usize>> {
        let s = self
            .selection
            .as_ref()
            .filter(|s| s.key == key && s.focus.byte != s.anchor.byte)?;
        let (a, b) = (s.anchor.byte, s.focus.byte);
        Some(a.min(b)..a.max(b))
    }

    pub fn highlight(&mut self, key: u64, range: std::ops::Range<usize>) {
        self.selection = Some(Selection {
            key,
            anchor: Caret::at(range.start),
            focus: Caret::at(range.end),
            dragging: false,
            action: None,
        });
        self.dirty = true;
    }

    pub fn copy_message(&self, clipboard: &mut dyn syna::edit::Clipboard) {
        let Some(card) = self
            .items
            .iter()
            .find(|c| Some(c.key) == self.list.selected())
        else {
            return;
        };
        if card.protected {
            return;
        }
        let text = if let Some(range) = self.selection_range(card.key) {
            &card.body[range]
        } else {
            &card.copy_text()
        };
        clipboard.write(text);
    }
}

impl Inbox {
    pub fn card_action(&mut self, action: Action) {
        let Some(target) = self.flow.active else {
            return;
        };
        let Some(key) = self.timeline.selected_message() else {
            return;
        };
        let state = self.flow.rooms.get_mut(&target).unwrap();
        let Some(id) = state.native(key) else { return };
        let Some(room) = self.accounts.store.room_mut(target) else {
            return;
        };
        let Some(msg) = room.messages.get_mut(&id) else {
            return;
        };
        if matches!(action, Action::Vote(_) | Action::React(_))
            && room.access != domain::Access::Member
        {
            return;
        }
        match action {
            Action::Photo => {
                self.show_photo(target, id);
                return;
            }
            Action::Reveal => {
                if !matches!(&msg.body, domain::Body::Formatted(rich) if rich.hidden()) {
                    return;
                }
                if state.revealed.remove(&id).is_none() {
                    state.revealed.insert(id, msg.revision);
                }
            }
            Action::Link(_) => return,
            Action::React(emoji) => {
                let mine = msg.reactions.iter().any(|r| r.mine && r.emoji == emoji);
                if let Some(live) = &mut self.live {
                    live.command(
                        target.session,
                        live::Request::React {
                            room: target.local,
                            id,
                            remove: mine,
                            emoji,
                        },
                    );
                    return;
                }
                if let Some(r) = msg.reactions.iter_mut().find(|r| r.emoji == emoji) {
                    r.mine = !mine;
                    r.count = if mine {
                        r.count.saturating_sub(1)
                    } else {
                        r.count + 1
                    };
                    msg.reactions.retain(|r| r.count > 0);
                } else {
                    msg.reactions.push(Reaction {
                        emoji,
                        peers: vec![],
                        count: 1,
                        mine: true,
                    });
                }
            }
            Action::Vote(i) => {
                let domain::Body::Poll(poll) = &mut msg.body else {
                    return;
                };
                let Some(answers) = poll.select(i) else {
                    return;
                };
                if let Some(live) = &mut self.live {
                    live.command(
                        target.session,
                        live::Request::Vote {
                            room: target.local,
                            id,
                            answers,
                        },
                    );
                    return;
                }
                for c in &mut poll.choices {
                    let chosen = answers.contains(&c.id);
                    if chosen != c.chosen
                        && let Some(n) = &mut c.votes
                    {
                        *n = if chosen { *n + 1 } else { n.saturating_sub(1) };
                    }
                    c.chosen = chosen;
                }
            }
        }
        self.refresh_thread();
    }
}

pub fn can_forward(target: Conversation, message: &domain::Message) -> bool {
    !message.protected
        && (matches!(message.body, domain::Body::Text(_))
            || matches!(&message.body,domain::Body::Formatted(r) if !r.hidden())
            || (target.session.account.adapter == "telegram"
                && matches!(message.body, domain::Body::Media(_))))
}

pub struct Forward {
    pub from: Conversation,
    pub message: domain::Message,
    pub to: Option<Conversation>,
}

impl Inbox {
    pub fn cancel_forward(&mut self) {
        if self.forward.take().is_some() {
            self.rebuild(false);
        }
    }

    pub fn forward_action(&mut self) {
        let Some(target) = self.flow.active else {
            return;
        };
        if let Some(fwd) = self.forward.take() {
            self.rebuild(false);
            if fwd.to != Some(target)
                || fwd.from.session != target.session
                || !self.writable()
                || self
                    .accounts
                    .store
                    .room(fwd.from)
                    .and_then(|r| r.messages.get(&fwd.message.id))
                    != Some(&fwd.message)
            {
                return;
            }
            if target.session.account.adapter == "telegram"
                && let Some(live) = &mut self.live
            {
                live.command(
                    target.session,
                    live::Request::Forward {
                        from: fwd.from.local,
                        id: fwd.message.id,
                        to: target.local,
                    },
                );
                return;
            }
            // Matrix forwards a plain text copy using the existing delivery queue.
            let state = self.flow.rooms.get_mut(&target).unwrap();
            let text = format!(
                "Forwarded from {}\n{}",
                fwd.message.sender,
                fwd.message.body.summary()
            );
            let draft = std::mem::replace(&mut state.draft, text);
            let reply = state.reply.take();
            state.queue();
            state.draft = draft;
            state.reply = reply;
            self.refresh_thread();
            self.latest();
            return;
        }
        let Some(id) = self
            .timeline
            .selected_message()
            .and_then(|key| self.flow.rooms[&target].native(key))
        else {
            return;
        };
        let Some(message) = self
            .accounts
            .store
            .room(target)
            .and_then(|r| r.messages.get(&id))
        else {
            return;
        };
        if !can_forward(target, message) {
            return;
        }
        self.forward = Some(Forward {
            from: target,
            message: message.clone(),
            to: None,
        });
        self.close_thread();
        self.folder(0);
    }
}
