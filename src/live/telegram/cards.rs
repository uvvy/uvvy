use super::*;
use crate::{
    domain::Body,
    rich::{Choice, Mark, Poll, Reaction, Rich, Span},
};
use grammers_client::media::Media;

pub(super) fn reactions(message: &Message, emoji: String, remove: bool) -> InputReactions {
    let mut list = message
        .reactions
        .iter()
        .filter(|r| r.mine && r.emoji != emoji)
        .map(|r| {
            e::Reaction::Emoji(t::ReactionEmoji {
                emoticon: if r.emoji == "❤️" {
                    "❤".into()
                } else {
                    r.emoji.clone()
                },
            })
        })
        .collect::<Vec<_>>();
    if !remove {
        // Telegram uses the unqualified heart as its native identifier.
        let emoticon = if emoji == "❤️" {
            "❤".to_owned()
        } else {
            emoji
        };
        list.push(e::Reaction::Emoji(t::ReactionEmoji { emoticon }));
    }
    list.into()
}

fn formatted(text: &str, entities: &[e::MessageEntity], label: &str) -> Body {
    let mut value = label.to_owned();
    if !label.is_empty() && !text.is_empty() {
        value.push('\n');
    }
    let mut offsets = vec![Some(value.len())];
    for (i, c) in text.char_indices() {
        if c.len_utf16() == 2 {
            offsets.push(None);
        }
        offsets.push(Some(value.len() + i + c.len_utf8()));
    }
    value.push_str(text);
    let range = |n: i32, len: i32| {
        let start = usize::try_from(n).ok()?;
        let end = start.checked_add(usize::try_from(len).ok()?)?;
        Some((*offsets.get(start)?)?..(*offsets.get(end)?)?)
    };
    let spans = entities
        .iter()
        .filter_map(|entity| {
            use e::MessageEntity::*;
            let (start, len, mark) = match entity {
                Bold(v) => (v.offset, v.length, Mark::Strong),
                Italic(v) => (v.offset, v.length, Mark::Emphasis),
                Strike(v) => (v.offset, v.length, Mark::Strike),
                Underline(v) => (v.offset, v.length, Mark::Underline),
                Spoiler(v) => (v.offset, v.length, Mark::Spoiler),
                Code(v) => (v.offset, v.length, Mark::Code),
                Pre(v) => (v.offset, v.length, Mark::Code),
                TextUrl(v) => (v.offset, v.length, Mark::Link(v.url.clone())),
                Url(v) => (
                    v.offset,
                    v.length,
                    Mark::Link(value.get(range(v.offset, v.length)?)?.to_owned()),
                ),
                _ => return None,
            };
            Some(Span {
                range: range(start, len)?,
                mark,
            })
        })
        .collect::<Vec<_>>();
    if spans.is_empty() && !label.is_empty() {
        Body::Media(value)
    } else {
        Rich::body(value, spans)
    }
}
fn poll(m: &t::MessageMediaPoll) -> Body {
    let e::Poll::Poll(p) = &m.poll;
    let e::TextWithEntities::Entities(question) = &p.question;
    let e::PollResults::Results(r) = &m.results;
    let choices = p
        .answers
        .iter()
        .filter_map(|a| {
            let e::PollAnswer::Answer(a) = a else {
                return None;
            };
            let e::TextWithEntities::Entities(text) = &a.text;
            let result = r.results.iter().flatten().find_map(|v| {
                let e::PollAnswerVoters::Voters(v) = v;
                (v.option == a.option).then_some(v)
            });
            Some(Choice {
                id: URL_SAFE_NO_PAD.encode(&a.option),
                text: text.text.clone(),
                votes: result.and_then(|v| v.voters).map(|v| v.max(0) as usize),
                chosen: result.is_some_and(|v| v.chosen),
            })
        })
        .collect::<Vec<_>>();
    Body::Poll(Box::new(Poll {
        question: question.text.clone(),
        closed: p.closed,
        limit: if p.multiple_choice { choices.len() } else { 1 },
        choices,
    }))
}

pub(super) fn project(m: &Native) -> Message {
    let mut message = Message::text(m.id() as u64, "");
    message.native = m.id().to_string();
    message.timestamp = m.date().as_second();
    message.own = m.outgoing();
    message.sender = if message.own {
        "You".into()
    } else {
        match m.sender().or_else(|| m.peer()) {
            Some(Peer::User(user)) if !user.full_name().is_empty() => user.full_name(),
            peer => peer.and_then(Peer::name).unwrap_or("Telegram").into(),
        }
    };
    message.reply_to = m.reply_to_message_id().map(|n| n as u64);
    if let Some(e::MessageReplyHeader::Header(h)) = m.reply_header() {
        if h.reply_to_peer_id.is_some() {
            // A foreign message ID must never resolve to a local message.
            message.reply_to = None;
        } else {
            message.thread_root = h.reply_to_top_id.or(h.reply_to_msg_id).map(|n| n as u64);
            if let Some(text) = &h.quote_text {
                let quoted = formatted(text, h.quote_entities.as_deref().unwrap_or_default(), "");
                message.quote_text = Some(crate::rich::excerpt(quoted.summary(), 120));
            }
        }
    }
    message.album = m.grouped_id().unwrap_or_default();
    let e::Message::Message(raw) = &m.raw else {
        message.body = if m.action().is_some() {
            Body::Service("Chat activity".into())
        } else {
            Body::Unsupported
        };
        return message;
    };
    message.protected = raw.noforwards;
    if let Some(e::MessageReactions::Reactions(info)) = &raw.reactions
        && !info.reactions_as_tags
    {
        message.reactions = info
            .results
            .iter()
            .filter_map(|r| {
                let e::ReactionCount::Count(r) = r;
                let e::Reaction::Emoji(emoji) = &r.reaction else {
                    return None;
                };
                Some(Reaction {
                    emoji: if emoji.emoticon == "❤" {
                        "❤️".into()
                    } else {
                        emoji.emoticon.clone()
                    },
                    count: r.count.max(0) as usize,
                    mine: r.chosen_order.is_some(),
                    peers: info
                        .recent_reactions
                        .iter()
                        .flatten()
                        .filter_map(|entry| {
                            let e::MessagePeerReaction::Reaction(peer) = entry;
                            let e::Reaction::Emoji(other) = &peer.reaction else {
                                return None;
                            };
                            let e::Peer::User(user) = &peer.peer_id else {
                                return None;
                            };
                            (other.emoticon == emoji.emoticon).then_some(user.user_id as u64)
                        })
                        .take(3)
                        .collect(),
                })
            })
            .collect();
    }
    if let Some(e::MessageMedia::Poll(p)) = &raw.media {
        message.media = "poll".into();
        message.body = poll(p);
        return message;
    }
    let (kind, label) = match m.media() {
        Some(Media::Photo(p)) if p.is_spoiler() || p.ttl_seconds().is_some() => {
            ("file", "Protected photo".into())
        }
        Some(Media::Photo(p)) if p.raw.photo.is_none() => ("file", "Photo unavailable".into()),
        Some(Media::Photo(p)) => {
            message.media_id = p.id() as u64;
            message.dimensions = photo::dimensions(p.thumbs());
            (
                "photo",
                if m.text().is_empty() {
                    "Photo".into()
                } else {
                    String::new()
                },
            )
        }
        Some(Media::Document(d)) if d.raw.document.is_none() => ("file", "File unavailable".into()),
        Some(Media::Document(d)) => {
            message.media_id = d.id() as u64;
            message.has_photo = photo::document_preview(&d);
            message.dimensions = photo::dimensions(d.thumbs());
            let mime = d.mime_type().unwrap_or("");
            let (kind, mut label) = if d.is_animated() {
                ("gif", String::from("Animation"))
            } else if mime.starts_with("video/") {
                ("video", String::from("Video"))
            } else if mime.starts_with("audio/") {
                (
                    "audio",
                    d.audio_title()
                        .or_else(|| d.name())
                        .unwrap_or("Audio")
                        .to_owned(),
                )
            } else {
                (
                    "file",
                    format!("File · {}", d.name().unwrap_or("Attachment")),
                )
            };
            if let Some(duration) = d.duration().filter(|v| v.is_finite() && *v > 0.) {
                let seconds = duration.round() as u64;
                label.push_str(&format!(" · {}:{:02}", seconds / 60, seconds % 60));
            }
            if let Some(size) = d.size() {
                label.push_str(&format!(" · {} KiB", size.div_ceil(1024)));
            }
            (kind, label)
        }
        Some(Media::Sticker(s)) => {
            message.media_id = s.document.id() as u64;
            message.has_photo = photo::document_preview(&s.document);
            message.dimensions = photo::dimensions(s.document.thumbs());
            ("sticker", format!("{} Sticker", s.emoji()))
        }
        Some(Media::WebPage(page)) => {
            if let Some(p) = photo::web_photo(&page) {
                message.media_id = p.id() as u64;
                message.dimensions = photo::dimensions(p.thumbs());
                message.has_photo = true;
            }
            let title = match &page.raw.webpage {
                e::WebPage::Page(p) => p.title.clone().or_else(|| p.site_name.clone()),
                _ => None,
            };
            ("link", title.unwrap_or_default())
        }
        Some(Media::Contact(_)) => ("contact", "Shared contact".into()),
        Some(Media::Geo(_) | Media::GeoLive(_) | Media::Venue(_)) => {
            ("location", "Shared location".into())
        }
        _ => ("text", String::new()),
    };
    message.media = kind.into();
    message.body = if m.text().is_empty() && label.is_empty() {
        Body::Unsupported
    } else {
        formatted(
            m.text(),
            m.fmt_entities().map_or(&[], Vec::as_slice),
            &label,
        )
    };
    message
}
#[test]
fn utf16_offsets_skip_broken_surrogates_in_captions() {
    let entities =
        [1, 2].map(|offset| e::MessageEntity::Bold(t::MessageEntityBold { offset, length: 2 }));
    let Body::Formatted(r) = formatted("🦀ив", &entities, "Photo") else {
        panic!()
    };
    assert_eq!(r.spans.len(), 1);
    assert_eq!(&r.text[r.spans[0].range.clone()], "ив");
}

#[test]
fn undo_one_reaction_keeps_other_chosen_emoji() {
    let mut m = Message::text(8, "Hi");
    m.reactions = ["👍", "❤️", "🔥"]
        .into_iter()
        .map(|emoji| Reaction {
            emoji: emoji.into(),
            mine: emoji != "🔥",
            count: 1,
            peers: vec![],
        })
        .collect();
    let result: Vec<e::Reaction> = reactions(&m, "👍".into(), true).into();
    assert!(matches!(result.as_slice(),[e::Reaction::Emoji(e)] if e.emoticon=="❤"));
}
