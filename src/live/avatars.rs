//! Fetch only avatars in the visible inbox. Both the conversation and the
//! download serial must still match when a late result arrives.
use super::*;
use syna::core::Bitmap;

#[derive(Default)]
pub(super) struct Avatars {
    sources: BTreeMap<Conversation, u64>,
    pending: BTreeMap<Conversation, (u64, oneshot::Sender<()>)>,
    images: BTreeMap<Conversation, Option<Bitmap>>,
    serial: u64,
}

impl Avatars {
    pub(super) fn set_source(&mut self, id: Conversation, source: Option<u64>) {
        if self.sources.get(&id).copied() == source {
            return;
        }
        self.images.remove(&id);
        self.pending.remove(&id);
        if let Some(key) = source {
            self.sources.insert(id, key);
        } else {
            self.sources.remove(&id);
        }
    }
    pub(super) fn finish(&mut self, id: Conversation, serial: u64, result: Result<Bitmap>) {
        if self.pending.get(&id).is_some_and(|(key, _)| *key == serial) {
            self.pending.remove(&id);
            self.images.insert(id, result.ok());
        }
    }
}

impl Live {
    pub fn avatar(&self, id: Conversation) -> Option<&Bitmap> {
        self.avatars.images.get(&id)?.as_ref()
    }

    pub fn show_avatars(&mut self, visible: BTreeSet<Conversation>) {
        let cache = &mut self.avatars;
        cache.pending.retain(|id, _| visible.contains(id));
        let trim = cache.images.len() >= 128;
        cache
            .images
            .retain(|id, image| visible.contains(id) || (!trim && image.is_some()));
        for target in visible {
            if self.avatars.pending.len() >= 3 {
                break;
            }
            let Some(&id) = self.avatars.sources.get(&target) else {
                continue;
            };
            if self.avatars.images.contains_key(&target)
                || self.avatars.pending.contains_key(&target)
            {
                continue;
            }
            self.avatars.serial += 1;
            let serial = self.avatars.serial;
            let (stop, cancel) = oneshot::channel();
            let room = target.local;
            if self.preview(
                target.session,
                Photo {
                    room,
                    id,
                    generation: PhotoTarget::Avatar { room, serial },
                    cancel,
                },
            ) {
                self.avatars.pending.insert(target, (serial, stop));
            }
        }
    }
}

// Keep two physical pixels per logical pixel at the default avatar size.
// Center crop first, then antialias the edge in straight-alpha RGBA.
pub(super) fn circular(source: &Bitmap) -> Bitmap {
    const SIDE: usize = 92;
    let (w, h) = (usize::from(source.width), usize::from(source.height));
    let side = w.min(h);
    let sample = |at: usize, extent: usize| (extent - side) / 2 + (2 * at + 1) * side / (2 * SIDE);
    let mut pixels = vec![0; SIDE * SIDE * 4];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let at = (sample(y, h) * w + sample(x, w)) * 4;
            let to = (y * SIDE + x) * 4;
            pixels[to..to + 4].copy_from_slice(&source.pixels[at..at + 4]);
            let r = SIDE as f32 / 2.;
            let d = (x as f32 + 0.5 - r).hypot(y as f32 + 0.5 - r);
            pixels[to + 3] = (f32::from(pixels[to + 3]) * (r + 0.5 - d).clamp(0., 1.)) as u8;
        }
    }
    Bitmap {
        width: SIDE as u16,
        height: SIDE as u16,
        pixels: pixels.into(),
    }
}
