//! Visible native folder shortcuts. Their identity includes the signed-in
//! session, even when two services use the same display name.
use super::*;
use syna_declarative::{syntax::Expr, template::Model};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Folder {
    pub session: domain::Session,
    pub name: String,
}

#[derive(Default)]
pub struct Rail {
    pub active: Option<Folder>,
    pub tabs: Vec<(Folder, usize)>,
    pub counts: [usize; 2],
}

impl Rail {
    pub fn refresh(
        &mut self,
        chats: &BTreeMap<u64, model::Chat>,
        finder: &search::Finder,
        height: f32,
    ) {
        let mut totals = BTreeMap::<Folder, usize>::new();
        self.counts = [0, 0];
        for chat in chats.values() {
            self.counts[0] += usize::from(chat.unread > 0);
            self.counts[1] += usize::from(!chat.draft.is_empty());
            if let Some(meta) = finder.metadata.get(&chat.target) {
                for name in &meta.groups {
                    let key = Folder {
                        session: chat.target.session,
                        name: name.clone(),
                    };
                    *totals.entry(key).or_default() += usize::from(chat.unread > 0);
                }
            }
        }
        // Keep access to the full folder browser and saved filters on short screens.
        let slots = ((height - HEADER) / 62.).floor() as usize;
        let capacity = slots.saturating_sub(5);
        let mut tabs: Vec<_> = totals.into_iter().collect();
        if let Some(index) = tabs
            .iter()
            .position(|(key, _)| Some(key) == self.active.as_ref())
            && capacity > 0
            && index >= capacity
        {
            tabs.swap(index, capacity - 1);
        }
        tabs.truncate(capacity);
        self.tabs = tabs;
    }

    pub fn populate(&self, model: &mut Model) {
        let rows = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, (folder, count))| {
                let session = folder.session.account;
                let source = format!(
                    "{}{}",
                    if session.adapter == "telegram" {
                        "T"
                    } else {
                        "M"
                    },
                    session.local
                );
                [
                    ("id".into(), Expr::Id(index as u64)),
                    ("label".into(), Expr::Text(rich::excerpt(&folder.name, 9))),
                    ("origin".into(), Expr::Text(source)),
                    (
                        "selected".into(),
                        Expr::Bool(self.active.as_ref() == Some(folder)),
                    ),
                    ("count".into(), view::count_label(*count)),
                ]
                .into()
            })
            .collect();
        model.collections.insert("inbox.native".into(), rows);
    }

    pub fn buttons<'a>(
        &'a self,
        screen: &'a Screen<()>,
    ) -> impl Iterator<Item = (Entity, &'a Folder)> {
        self.tabs
            .iter()
            .enumerate()
            .filter_map(|(i, (key, _))| Some((screen.entity(&[&i.to_string()])?, key)))
    }
}
