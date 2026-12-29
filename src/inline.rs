//! Album layout and hit testing share one set of rectangles. Keep network
//! identity separate from the stable row key of an acknowledged local send.
use super::*;
use syna::core::Bitmap;
use workflow::Card;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tile {
    pub id: u64,
    pub key: u64,
    pub album: i64,
    pub dimensions: Option<(u32, u32)>,
    pub caption: std::ops::Range<usize>,
}

pub fn group(cards: Vec<Card>) -> Vec<Card> {
    let mut rows: Vec<Card> = Vec::with_capacity(cards.len());
    for mut card in cards {
        let Some(row) = rows.last_mut().filter(|row| {
            row.author == card.author
                && row.mine == card.mine
                && row.tiles.len() < 10
                && row
                    .tiles
                    .first()
                    .zip(card.tiles.first())
                    .is_some_and(|(a, b)| a.album != 0 && a.album == b.album)
        }) else {
            rows.push(card);
            continue;
        };
        // The newest key survives prepending an older page of the album.
        row.key = card.key;
        if !row.detail.starts_with("First unread") {
            row.detail = card.detail;
        }
        if row.reply.is_empty() {
            row.reply = card.reply;
        }
        if !row.body.is_empty() && !card.body.is_empty() {
            row.body.push('\n');
        }
        let offset = row.body.len();
        let shift = |range: &mut std::ops::Range<usize>| {
            range.start += offset;
            range.end += offset;
        };
        for s in &mut card.spans {
            shift(&mut s.range);
        }
        for (range, _) in &mut card.actions {
            shift(range);
        }
        shift(&mut card.tiles[0].caption);
        row.body.push_str(&card.body);
        row.spans.extend(card.spans);
        row.actions.extend(card.actions);
        row.tiles.extend(card.tiles);
    }
    rows
}

impl Tile {
    fn aspect(&self) -> f32 {
        match self.dimensions {
            Some((w, h)) if w > 0 && h > 0 => (w as f32 / h as f32).clamp(0.45, 4.0),
            _ => 1.5,
        }
    }
}

impl Card {
    fn media_top(&self) -> f32 {
        if self.reply.is_empty() { 34. } else { 56. }
    }

    pub fn media_height(&self, width: f32) -> f32 {
        if self.tiles.is_empty() {
            return 0.;
        }
        self.body_top(width) - self.media_top() - 9.
    }

    pub fn body_top(&self, width: f32) -> f32 {
        if self.tiles.is_empty() {
            return self.media_top();
        }
        let last = self.tile_rect(self.tiles.len() - 1, width);
        last.y + last.size.height + 9.
    }

    // Use dimensions from the message, never from a late download. Balance
    // short rows (e.g. seven images become 3 + 2 + 2) and preserve aspect.
    pub fn tile_rect(&self, index: usize, width: f32) -> Rect {
        // The text column has an 11 px inset on each edge. Media is full bleed.
        let width = width + 22.;
        let n = self.tiles.len();
        let rows = n.div_ceil(3);
        let mut y = self.media_top();
        let mut start = 0;
        for row in 0..rows {
            let count = n / rows + usize::from(row < n % rows);
            let strip = &self.tiles[start..start + count];
            // Fill the run so Wrap starts a new line at each balanced break.
            // Reserve a fraction of a logical pixel for floating-point rounding.
            let available = (width - 0.01 - 4. * (count - 1) as f32).max(1.);
            let unit = available / strip.iter().map(Tile::aspect).sum::<f32>();
            let height = unit.clamp(1., if n == 1 { 340. } else { 224. });
            if index < start + count {
                let x = strip[..index - start]
                    .iter()
                    .map(|t| t.aspect() * unit + 4.)
                    .sum();
                return Rect {
                    x,
                    y,
                    size: Size {
                        width: (self.tiles[index].aspect() * unit).max(1.),
                        height,
                    },
                };
            }
            start += count;
            y += height + 4.;
        }
        unreachable!("invalid media tile")
    }
}

pub trait MediaParts {
    fn tile(&self, id: &str) -> Option<Entity>;
    fn pixels(&self, id: &str) -> Option<Entity>;
}

impl MediaParts for Screen<()> {
    fn tile(&self, id: &str) -> Option<Entity> {
        self.entity(&["bubble", "content", "media", "tiles", id])
    }
    fn pixels(&self, id: &str) -> Option<Entity> {
        self.entity(&["bubble", "content", "media", "tiles", id, "frame", "pixels"])
    }
}

impl Timeline {
    pub fn media_buttons(&self) -> Vec<(Entity, u64, String)> {
        let mut buttons = vec![];
        for (row, _) in self.list.rows() {
            let item = self.items.iter().find(|c| c.key == row).unwrap();
            for (index, tile) in item.tiles.iter().enumerate() {
                if let Some(entity) = self.cards[&row].tile(&tile.id.to_string()) {
                    let caption = &item.body[tile.caption.clone()];
                    let label = format!(
                        "Open image {} of {}. {caption}",
                        index + 1,
                        item.tiles.len()
                    );
                    buttons.push((entity, tile.key, label));
                }
            }
        }
        buttons
    }

    pub fn select_message(&mut self, key: u64) {
        let row = self
            .items
            .iter()
            .find(|c| c.tiles.iter().any(|tile| tile.key == key))
            .map_or(key, |c| c.key);
        self.list.apply(ListAction::Select(row));
        self.member = Some(key);
    }

    pub fn selected_message(&self) -> Option<u64> {
        let row = self.list.selected()?;
        Some(
            self.member
                .filter(|key| {
                    self.items
                        .iter()
                        .any(|c| c.key == row && c.tiles.iter().any(|t| t.key == *key))
                })
                .unwrap_or(row),
        )
    }
}

#[derive(Default)]
pub struct Previews {
    pub images: BTreeMap<u64, Bitmap>,
    pub failed: BTreeMap<u64, &'static str>,
    #[cfg(feature = "live")]
    pending: BTreeMap<u64, (u64, tokio::sync::oneshot::Sender<()>)>,
    #[cfg(feature = "live")]
    serial: u64,
}

impl Previews {
    pub fn clear(&mut self) {
        self.images.clear();
        self.failed.clear();
        #[cfg(feature = "live")]
        self.pending.clear();
    }
}

#[cfg(feature = "live")]
impl Previews {
    pub fn retain(&mut self, valid: impl Fn(&u64) -> bool) {
        self.images.retain(|id, _| valid(id));
        self.pending.retain(|id, _| valid(id));
        self.failed.retain(|id, _| valid(id));
    }

    pub fn finish(&mut self, id: u64, serial: u64, result: live::Result<Bitmap>) -> bool {
        if !self
            .pending
            .get(&id)
            .is_some_and(|(token, _)| *token == serial)
        {
            return false;
        }
        self.pending.remove(&id);
        match result {
            Ok(image) => {
                self.images.insert(id, image);
            }
            Err(error) => {
                self.failed.insert(id, error);
            }
        }
        true
    }

    pub fn cache_viewer_image(&mut self, id: u64, bitmap: &Bitmap) {
        self.pending.remove(&id);
        self.failed.remove(&id);
        self.images.entry(id).or_insert_with(|| thumbnail(bitmap));
    }

    pub fn request(&mut self, visible: &[u64], target: Conversation, live: &mut live::Live) {
        self.pending.retain(|id, _| visible.contains(id));
        self.failed.retain(|id, _| visible.contains(id));
        // Retain a small working set for backscroll, never evict a visible tile.
        if self.images.len() > 24 {
            self.images.retain(|id, _| visible.contains(id));
        }
        for &id in visible {
            if self.pending.len() >= 3 {
                break;
            }
            if self.images.contains_key(&id)
                || self.pending.contains_key(&id)
                || self.failed.contains_key(&id)
            {
                continue;
            }
            self.serial += 1;
            let (stop, cancel) = tokio::sync::oneshot::channel();
            let request = live::Photo {
                room: target.local,
                id,
                generation: live::PhotoTarget::Inline {
                    id,
                    serial: self.serial,
                },
                cancel,
            };
            if !live.preview(target.session, request) {
                break;
            }
            self.pending.insert(id, (self.serial, stop));
        }
    }
}

// Bound decoded inline images independently from the full-window viewer.
#[cfg(feature = "live")]
pub fn thumbnail(source: &Bitmap) -> Bitmap {
    let (w, h) = (usize::from(source.width), usize::from(source.height));
    let longest = w.max(h);
    if longest <= 640 {
        return source.clone();
    }
    let width = (w * 640 / longest).max(1);
    let height = (h * 640 / longest).max(1);
    let mut pixels = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let at = (y * h / height * w + x * w / width) * 4;
            pixels.extend_from_slice(&source.pixels[at..at + 4]);
        }
    }
    Bitmap {
        width: width as u16,
        height: height as u16,
        pixels: pixels.into(),
    }
}
