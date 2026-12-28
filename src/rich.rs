//! Normalized UTF-8 message content. Adapters resolve native offsets before projection.
use crate::domain::Body;
use serde::{Deserialize, Serialize};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
    Strong,
    Emphasis,
    Code,
    Link(String),
    Spoiler,
    Strike,
    Underline,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub range: Range<usize>,
    pub mark: Mark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rich {
    pub text: String,
    pub spans: Vec<Span>,
}

impl Rich {
    pub fn body(text: String, mut spans: Vec<Span>) -> Body {
        spans.retain(|s| text.get(s.range.clone()).is_some_and(|t| !t.is_empty()));
        if spans.is_empty() {
            Body::Text(text)
        } else {
            Body::Formatted(Box::new(Self { text, spans }))
        }
    }

    pub fn markdown(source: &str) -> Body {
        use syna_markdown::{Document, InlineKind, Kind};
        let mut text = String::new();
        let mut spans = vec![];
        for block in Document::parse(source).blocks {
            if !text.is_empty() {
                text.push('\n');
            }
            let start = text.len();
            text.push_str(&block.text);
            if block.kind == Kind::Code {
                spans.push(Span {
                    range: start..text.len(),
                    mark: Mark::Code,
                });
            }
            for inline in block.inline {
                let mark = match inline.kind {
                    InlineKind::Strong => Mark::Strong,
                    InlineKind::Emphasis => Mark::Emphasis,
                    InlineKind::Strike => Mark::Strike,
                    InlineKind::Code => Mark::Code,
                    InlineKind::Link(url) => Mark::Link(url),
                };
                spans.push(Span {
                    mark,
                    range: start + inline.display.start..start + inline.display.end,
                });
            }
        }
        Self::body(text, spans)
    }

    pub fn hidden(&self) -> bool {
        self.spans.iter().any(|s| s.mark == Mark::Spoiler)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub text: String,
    pub votes: Option<usize>,
    pub chosen: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Poll {
    pub question: String,
    pub choices: Vec<Choice>,
    pub limit: usize,
    pub closed: bool,
}

impl Poll {
    pub fn select(&self, index: usize) -> Option<Vec<String>> {
        if self.closed || self.limit == 0 {
            return None;
        }
        let choice = self.choices.get(index)?;
        let mut selected: Vec<_> = self
            .choices
            .iter()
            .filter(|c| c.chosen && c.id != choice.id && self.limit > 1)
            .map(|c| c.id.clone())
            .collect();
        if !choice.chosen {
            selected.push(choice.id.clone());
        }
        (selected.len() <= self.limit).then_some(selected)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reaction {
    pub emoji: String,
    pub count: usize,
    pub mine: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Photo,
    Vote(usize),
    Reveal,
    Link(String),
    React,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Presentation {
    pub text: String,
    pub spans: Vec<Span>,
    pub actions: Vec<(Range<usize>, Action)>,
}

impl Presentation {
    fn append(&mut self, text: &str, action: Action) {
        let start = self.text.len();
        self.text.push_str(text);
        self.actions.push((start..self.text.len(), action));
    }

    fn visible(&mut self, rich: &Rich, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        let offset = self.text.len();
        self.text.push_str(&rich.text[range.clone()]);
        for span in &rich.spans {
            if span.range.start < range.start || span.range.end > range.end {
                continue;
            }
            let mapped =
                offset + (span.range.start - range.start)..offset + (span.range.end - range.start);
            if let Mark::Link(target) = &span.mark {
                self.actions
                    .push((mapped.clone(), Action::Link(target.clone())));
            }
            self.spans.push(Span {
                range: mapped,
                mark: span.mark.clone(),
            });
        }
    }

    pub fn project(body: &Body, revealed: bool, reactions: &[Reaction]) -> Self {
        let mut p = Self::default();
        match body {
            Body::Formatted(rich) if rich.hidden() && !revealed => {
                // Merge overlapping spoilers before projecting visible chunks. Never
                // retain a link target that crosses a concealed range.
                let mut hidden: Vec<_> = rich
                    .spans
                    .iter()
                    .filter(|s| s.mark == Mark::Spoiler)
                    .map(|s| s.range.clone())
                    .collect();
                hidden.sort_by_key(|r| r.start);
                let mut cursor = 0;
                for range in hidden {
                    if range.start >= cursor {
                        p.visible(rich, cursor..range.start);
                        p.append("▧ Reveal", Action::Reveal);
                    }
                    cursor = cursor.max(range.end);
                }
                p.visible(rich, cursor..rich.text.len());
            }
            Body::Formatted(rich) => {
                p.visible(rich, 0..rich.text.len());
                if rich.hidden() {
                    p.append("\nHide spoiler", Action::Reveal);
                }
            }
            Body::Poll(poll) => {
                p.text = poll.question.clone();
                p.spans.push(Span {
                    range: 0..p.text.len(),
                    mark: Mark::Strong,
                });
                for (i, c) in poll.choices.iter().enumerate() {
                    let state = if c.chosen { "●" } else { "○" };
                    let votes = c.votes.map(|n| format!("   ·   {n}")).unwrap_or_default();
                    p.text.push('\n');
                    let option = format!("{state}  {}. {}{votes}", i + 1, c.text);
                    if poll.closed {
                        p.text.push_str(&option);
                    } else {
                        p.append(&option, Action::Vote(i));
                    }
                }
                p.text.push_str(if poll.closed {
                    "\nPoll closed"
                } else if poll.limit > 1 {
                    "\nChoose multiple answers"
                } else {
                    "\nChoose one answer"
                });
            }
            _ => p.text = body.summary().to_owned(),
        }
        if !reactions.is_empty() {
            p.text.push('\n');
            for r in reactions.iter().take(12) {
                let label = format!(
                    "{} {}{}   ",
                    r.emoji,
                    r.count,
                    if r.mine { " ✓" } else { "" }
                );
                if r.emoji == "👍" {
                    p.append(&label, Action::React)
                } else {
                    p.text.push_str(&label);
                }
            }
        }
        p
    }
}

pub fn excerpt(value: &str, limit: usize) -> String {
    let mut clusters = value.graphemes(true);
    let mut s: String = clusters.by_ref().take(limit).collect();
    if clusters.next().is_some() {
        s.push('…');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_text_is_literal_and_markdown_offsets_apply_to_the_display() {
        let src = "🦀 **bold** and `code`";
        let plain = Presentation::project(&Body::Text(src.into()), false, &[]);
        assert_eq!(plain.text, src);
        let rich = Presentation::project(&Rich::markdown(src), false, &[]);
        assert_eq!(rich.text, "🦀 bold and code");
        assert!(
            rich.spans
                .iter()
                .any(|s| s.mark == Mark::Strong && &rich.text[s.range.clone()] == "bold")
        );
        assert_eq!(excerpt("👩‍💻 test", 1), "👩‍💻…");
    }

    #[test]
    fn spoilers_are_hidden_in_previews_and_copied_text_until_revealed() {
        let body = Rich::body(
            "secret".into(),
            vec![Span {
                range: 0..6,
                mark: Mark::Spoiler,
            }],
        );
        assert_eq!(body.summary(), "Spoiler");
        assert!(
            !Presentation::project(&body, false, &[])
                .text
                .contains("secret")
        );
        assert!(
            Presentation::project(&body, true, &[])
                .text
                .contains("secret")
        );
    }

    #[test]
    fn inline_spoilers_merge_and_remap_visible_links() {
        let body = Rich::body(
            "🦀 secret here".into(),
            vec![
                Span {
                    range: 6..11,
                    mark: Mark::Spoiler,
                },
                Span {
                    range: 5..9,
                    mark: Mark::Spoiler,
                },
                Span {
                    range: 5..11,
                    mark: Mark::Link("hidden".into()),
                },
                Span {
                    range: 12..16,
                    mark: Mark::Link("visible".into()),
                },
            ],
        );
        let display = Presentation::project(&body, false, &[]);
        assert_eq!(display.text, "🦀 ▧ Reveal here");
        assert_eq!(display.actions.len(), 2);
        let (range, action) = &display.actions[1];
        assert_eq!(&display.text[range.clone()], "here");
        assert_eq!(action, &Action::Link("visible".into()));
    }
}
