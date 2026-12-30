//! Measurements shared by the virtual list and the message descriptor.
use super::*;
use syna::core::Bitmap;
use workflow::Card;

impl rich::Reaction {
    pub fn participants(&self) -> &[u64] {
        if (1..=3).contains(&self.count) && self.peers.len() == self.count {
            &self.peers
        } else {
            &[]
        }
    }

    pub fn width(&self) -> f32 {
        if !self.participants().is_empty() {
            47. + 18. * (self.count - 1) as f32
        } else {
            32. + self.count.to_string().len() as f32 * 9.
        }
    }
}

impl Card {
    pub fn status(&self) -> String {
        if self.tiles.len() > 1 {
            format!("Album · {}  {}", self.tiles.len(), self.detail)
        } else {
            self.detail.clone()
        }
    }

    pub fn copy_text(&self) -> String {
        let mut text = self.body.clone();
        for (i, (_, reaction)) in self.reactions.iter().enumerate() {
            text.push_str(if i == 0 { "\n" } else { "   " });
            text.push_str(&format!("{} {}", reaction.emoji, reaction.count));
        }
        text
    }

    pub fn author_color(&self) -> &'static str {
        if self.mine {
            return "#33885e";
        }
        const COLORS: [&str; 6] = [
            "#1286c2", "#d65a14", "#8955c4", "#008782", "#c84378", "#41831c",
        ];
        let hash = self
            .author
            .bytes()
            .fold(0usize, |n, b| n.wrapping_mul(31).wrapping_add(b.into()));
        COLORS[hash % COLORS.len()]
    }

    pub fn time_width(&self, width: f32) -> f32 {
        let n = self.detail.chars().count() + if self.tiles.len() > 1 { 13 } else { 0 };
        (7.5 * n as f32).min((width - 60.).max(1.))
    }

    pub fn reaction_width(&self, limit: f32) -> f32 {
        if self.reactions.is_empty() {
            return 0.;
        }
        self.time_width(limit)
            + self
                .reactions
                .iter()
                .map(|(_, r)| r.width() + 4.)
                .sum::<f32>()
    }

    pub fn footer_height(&self, width: f32) -> f32 {
        if self.reactions.is_empty() {
            return if self.reply.is_some() || !self.tiles.is_empty() {
                16.
            } else {
                0.
            };
        }
        let limit = width - self.time_width(width) - 4.;
        let mut height = 22.;
        let mut used = 0.;
        for (_, r) in &self.reactions {
            if used > 0. && used + r.width() > limit {
                used = 0.;
                height += 26.;
            }
            used += r.width() + 4.;
        }
        height
    }

    pub fn decorate_preview(
        &self,
        ui: &mut Ui,
        screen: &Screen<()>,
        width: f32,
        previews: &inline::Previews,
        faces: &BTreeMap<u64, Bitmap>,
    ) {
        let bitmap = |ui: &mut Ui, entity: Entity, image: Option<Bitmap>| {
            if let Some(image) = image {
                ui.world.set(entity, PaintStyle::BITMAP, image).unwrap();
            } else {
                ui.world.clear(entity, PaintStyle::BITMAP).unwrap();
            }
        };
        if let Some(q) = &self.reply
            && let Some(panel) = screen.entity(&["bubble", "content", "quote", "inset", "panel"])
        {
            let mut layers = view::rounded(width, 40., 5., 0xf1e9ffff).to_vec();
            layers.extend_from_slice(&view::rounded(3., 40., 1.5, 0x9252e5ff));
            ui.world
                .set(panel, PaintStyle::LAYERS, layers.into())
                .unwrap();
            if let Some(photo) = screen.entity(&[
                "bubble", "content", "quote", "inset", "panel", "preview", "photo",
            ]) {
                bitmap(ui, photo, previews.images.get(&q.id).map(thumbnail));
            }
        }
        for (i, (_, r)) in self.reactions.iter().enumerate() {
            for (slot, id) in ["avatar", "second", "third"]
                .into_iter()
                .zip(r.participants())
            {
                if let Some(entity) = screen.entity(&[
                    "bubble",
                    "content",
                    "footer",
                    "inset",
                    "line",
                    "pills",
                    &i.to_string(),
                    "contents",
                    "portraits",
                    slot,
                ]) {
                    bitmap(ui, entity, faces.get(id).cloned());
                }
            }
        }
    }
}

fn thumbnail(source: &Bitmap) -> Bitmap {
    const SIDE: usize = 64;
    let (w, h) = (source.width as usize, source.height as usize);
    let side = w.min(h);
    let sample = |i: usize, extent: usize| (extent - side) / 2 + (2 * i + 1) * side / (2 * SIDE);
    let mut pixels = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let at = (sample(y, h) * w + sample(x, w)) * 4;
            pixels.extend_from_slice(&source.pixels[at..at + 4]);
        }
    }
    Bitmap {
        width: SIDE as u16,
        height: SIDE as u16,
        pixels: pixels.into(),
    }
}

#[derive(Clone, PartialEq)]
pub enum Inline {
    Jump(u64),
    React(u64, String),
}
impl Inbox {
    pub fn inline_buttons(&self) -> Vec<(Entity, Inline, String)> {
        let Some(target) = self.flow.active else {
            return vec![];
        };
        let mut buttons = vec![];
        let writable = self.writable();
        for (row, _) in self.timeline.list.rows() {
            let Some(screen) = self.timeline.cards.get(&row) else {
                continue;
            };
            let Some(card) = self.timeline.items.iter().find(|c| c.key == row) else {
                continue;
            };
            if let Some(q) = &card.reply
                && self
                    .accounts
                    .store
                    .room(target)
                    .is_some_and(|r| r.messages.contains_key(&q.id))
                && let Some(id) = screen.entity(&["bubble", "content", "quote", "inset", "panel"])
            {
                buttons.push((
                    id,
                    Inline::Jump(q.id),
                    format!("Go to message from {}", q.author),
                ));
            }
            if writable {
                for (i, (key, r)) in card.reactions.iter().enumerate() {
                    if let Some(id) = screen.entity(&[
                        "bubble",
                        "content",
                        "footer",
                        "inset",
                        "line",
                        "pills",
                        &i.to_string(),
                    ]) {
                        let label = if r.mine {
                            "Remove reaction"
                        } else {
                            "React with"
                        };
                        buttons.push((
                            id,
                            Inline::React(*key, r.emoji.clone()),
                            format!("{label} {}, {}", r.emoji, r.count),
                        ));
                    }
                }
            }
        }
        buttons
    }

    pub fn activate_inline(&mut self, action: Inline) {
        if let Some(target) = self.flow.active {
            match action {
                Inline::Jump(id) => self.select_message(target, id),
                Inline::React(key, emoji) => {
                    self.timeline.select_message(key);
                    self.card_action(rich::Action::React(emoji));
                }
            }
        }
    }
}
