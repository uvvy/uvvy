use super::*;
use crate::rich::{Choice, Mark, Poll, Rich, Span};
use matrix_sdk::ruma::{
    UserId,
    events::{
        poll::start::PollKind,
        room::message::{MessageFormat, MessageType},
    },
};

fn html(input: &str) -> Body {
    fn append(node: ruma_html::NodeRef, text: &mut String, spans: &mut Vec<Span>) {
        if let Some(t) = node.as_text() {
            text.push_str(&t.borrow());
            return;
        }
        let Some(element) = node.as_element() else {
            return;
        };
        let name = element.name.local.as_ref();
        if name == "mx-reply" {
            return;
        }
        if name == "br" {
            text.push('\n');
            return;
        }
        if matches!(name, "p" | "li" | "pre" | "blockquote")
            && !text.is_empty()
            && !text.ends_with('\n')
        {
            text.push('\n');
        }
        let start = text.len();
        for child in node.children() {
            append(child, text, spans);
        }
        let attr = |key: &str| {
            element
                .attrs
                .borrow()
                .iter()
                .find(|a| a.name.local.as_ref() == key)
                .map(|a| a.value.to_string())
        };
        let mark = match name {
            "b" | "strong" => Mark::Strong,
            "i" | "em" => Mark::Emphasis,
            "code" | "pre" => Mark::Code,
            "s" | "del" => Mark::Strike,
            "u" => Mark::Underline,
            "span" if attr("data-mx-spoiler").is_some() => Mark::Spoiler,
            "a" => {
                if let Some(href) = attr("href") {
                    Mark::Link(href)
                } else {
                    return;
                }
            }
            _ => return,
        };
        spans.push(Span {
            range: start..text.len(),
            mark,
        });
    }
    let html = ruma_html::Html::parse(input);
    html.sanitize();
    let mut text = String::new();
    let mut spans = vec![];
    for node in html.children() {
        append(node, &mut text, &mut spans);
    }
    Rich::body(text, spans)
}

pub(super) fn project(content: &TimelineItemContent, user: Option<&UserId>) -> Body {
    if let Some(s) = content.as_sticker() {
        return Body::Media(format!("Sticker · {}", s.content().body));
    }
    if let Some(m) = content.as_message() {
        match m.msgtype() {
            MessageType::Image(_) => return Body::Media(format!("Photo · {}", m.body())),
            MessageType::File(_) => return Body::Media(format!("File · {}", m.body())),
            MessageType::Video(_) => return Body::Media(format!("Video · {}", m.body())),
            MessageType::Audio(_) => return Body::Media(format!("Audio · {}", m.body())),
            MessageType::Text(t) => {
                if let Some(formatted) = &t.formatted
                    && formatted.format == MessageFormat::Html
                {
                    let body = html(&formatted.body);
                    if !body.summary().is_empty() {
                        return body;
                    }
                }
            }
            _ => {}
        }
        Body::Text(m.body().to_owned())
    } else if let Some(poll) = content.as_poll() {
        let result = poll.results();
        let closed = result.end_time.is_some();
        let show = closed || result.kind == PollKind::Disclosed;
        Body::Poll(Box::new(Poll {
            question: result.question,
            limit: result.max_selections as usize,
            closed,
            choices: result
                .answers
                .into_iter()
                .map(|a| {
                    let votes = result.votes.get(&a.id);
                    Choice {
                        id: a.id,
                        text: a.text,
                        votes: show.then_some(votes.map_or(0, Vec::len)),
                        chosen: user
                            .is_some_and(|id| votes.is_some_and(|v| v.iter().any(|u| u == id))),
                    }
                })
                .collect(),
        }))
    } else if content.is_sticker() {
        Body::Media("Sticker".into())
    } else if content.is_redacted() {
        Body::Redacted
    } else if content.is_unable_to_decrypt() {
        Body::Encrypted
    } else {
        match content {
            TimelineItemContent::MembershipChange(_) => {
                Body::Service("Room membership changed".into())
            }
            TimelineItemContent::ProfileChange(_) => Body::Service("Profile updated".into()),
            TimelineItemContent::OtherState(_) => Body::Service("Room settings updated".into()),
            _ => Body::Unsupported,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matrix_markup_excludes_reply_fallback_and_hidden_previews() {
        let body = html(
            "<mx-reply>previous</mx-reply><strong>🦀</strong> <span data-mx-spoiler>secret</span>",
        );
        assert_eq!(body.summary(), "Spoiler");
        let Body::Formatted(r) = body else { panic!() };
        assert_eq!(r.text, "🦀 secret");
        assert_eq!(&r.text[r.spans[0].range.clone()], "🦀");
    }
}
