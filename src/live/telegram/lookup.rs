use super::*;
use search::{
    FolderChange, Hit, Lookup, Page,
    Scope::{self, *},
    Target,
};

const DENIED: &str = "List unavailable or access denied";
const FAILED: &str = "Telegram lookup failed";
const LIMIT: i32 = 100;

pub(super) fn handles(names: Option<&t::Usernames>) -> String {
    names
        .into_iter()
        .flat_map(|u| &u.active_usernames)
        .map(|name| format!("@{name}"))
        .collect::<Vec<_>>()
        .join(" ")
}

impl State {
    pub(super) fn handle(&self, chat: &t::Chat) -> String {
        match &chat.r#type {
            e::ChatType::Private(p) => self.handles.get(&p.user_id),
            e::ChatType::Supergroup(g) => self.group_handles.get(&g.supergroup_id),
            _ => None,
        }
        .cloned()
        .unwrap_or_default()
    }

    fn folder_page(&self, s: Session) -> Page {
        let hits = self
            .order
            .iter()
            .filter_map(|&id| {
                let title = self.folders.get(&id)?;
                Some(Hit::new(
                    Target::Folder(s, id, title.clone()),
                    title,
                    "Telegram folder",
                ))
            })
            .collect();
        Page {
            hits,
            next: String::new(),
        }
    }

    pub(super) async fn folder(&mut self, s: Session, id: i32, op: FolderChange) -> search::Reply {
        use FolderChange::*;
        match op {
            Create(chat, name) => {
                let mut folder = t::ChatFolder {
                    color_id: -1,
                    included_chat_ids: vec![chat as i64],
                    ..Default::default()
                };
                folder.name.text.text = name;
                let e::ChatFolderInfo::ChatFolderInfo(info) = td::create_chat_folder(folder, id)
                    .await
                    .map_err(|_| DENIED)?;
                self.folders.insert(info.id, info.name.text.text);
                self.order.push(info.id);
            }
            Earlier(folder) => {
                let i = self
                    .order
                    .iter()
                    .position(|v| *v == folder)
                    .filter(|i| *i > 0)
                    .ok_or("Already first or folder unavailable")?;
                let mut order = self.order.clone();
                order.swap(i, i - 1);
                td::reorder_chat_folders(order.clone(), self.main_position, id)
                    .await
                    .map_err(|_| DENIED)?;
                self.order = order;
            }
            Rename(folder, _) | Toggle(folder, _) => {
                let e::ChatFolder::ChatFolder(mut data) =
                    td::get_chat_folder(folder, id).await.map_err(|_| DENIED)?;
                match op {
                    Rename(_, name) => {
                        data.name.text = t::FormattedText {
                            text: name,
                            entities: vec![],
                        };
                    }
                    Toggle(_, chat) => {
                        let chat = chat as i64;
                        let included=self.chats.get(&chat).is_some_and(|c|c.positions.iter().any(|p|matches!(&p.list,e::ChatList::Folder(t) if t.chat_folder_id==folder && p.order!=0)));
                        set_membership(&mut data, chat, !included);
                    }
                    _ => unreachable!(),
                }
                let e::ChatFolderInfo::ChatFolderInfo(info) =
                    td::edit_chat_folder(folder, data, id)
                        .await
                        .map_err(|_| DENIED)?;
                self.folders.insert(folder, info.name.text.text);
            }
        }
        Ok(self.folder_page(s))
    }

    fn sender(&self, who: &e::MessageSender) -> (String, String, String) {
        match who {
            e::MessageSender::User(u) => (
                format!("user/{}", u.user_id),
                self.users
                    .get(&u.user_id)
                    .cloned()
                    .unwrap_or_else(|| u.user_id.to_string()),
                self.handles.get(&u.user_id).cloned().unwrap_or_default(),
            ),
            e::MessageSender::Chat(c) => (
                format!("chat/{}", c.chat_id),
                self.chats
                    .get(&c.chat_id)
                    .map(|chat| chat.title.clone())
                    .unwrap_or_else(|| c.chat_id.to_string()),
                String::new(),
            ),
        }
    }

    fn message_hit(&self, s: Session, m: t::Message) -> Hit {
        let id = Conversation {
            session: s,
            local: m.chat_id as u64,
        };
        let chat = self.chats.get(&m.chat_id).map_or("", |c| c.title.as_str());
        let (_, sender, handle) = self.sender(&m.sender_id);
        let mut h = Hit::new(
            Target::Message(id, m.id as u64),
            body(&m.content).summary(),
            format!("{chat} · {sender} {handle}"),
        );
        h.sender = if m.is_outgoing { "You".into() } else { sender };
        h.timestamp = m.date.into();
        h.thread = topic(&m).or(Some(m.id as u64));
        h.media = media(&m.content).into();
        h
    }

    pub(super) async fn lookup(&self, s: Session, id: i32, req: Lookup) -> search::Reply {
        let mut page = Page::default();
        let kind = req.scope;
        let offset = req.cursor.parse::<i32>().unwrap_or_default();
        let room = req.room.map(|n| n as i64);
        let text = req.text;
        if text.is_empty() && matches!(kind, All | Chats | History | Messages | Emoji) {
            return Err("Enter a search word or hashtag");
        }
        if matches!(kind, All | Chats) && req.cursor.is_empty() {
            let e::Chats::Chats(chats) = td::search_chats_on_server(text.clone(), LIMIT, id)
                .await
                .map_err(|_| FAILED)?;
            for chat in chats.chat_ids {
                let e::Chat::Chat(c) = td::get_chat(chat, id).await.map_err(|_| FAILED)?;
                let target = Target::Chat(Conversation {
                    session: s,
                    local: chat as u64,
                });
                page.hits.push(Hit::new(target, &c.title, self.handle(&c)));
            }
        }
        if matches!(kind, Contacts | All) && req.cursor.is_empty() {
            let e::Users::Users(users) = td::search_contacts(text.clone(), LIMIT, id)
                .await
                .map_err(|_| DENIED)?;
            for uid in users.user_ids {
                let e::User::User(u) = td::get_user(uid, id).await.map_err(|_| FAILED)?;
                let target = if self.chats.contains_key(&uid) {
                    Target::Chat(Conversation {
                        session: s,
                        local: uid as u64,
                    })
                } else {
                    Target::Item(s, Contacts, format!("user/{uid}"))
                };
                page.hits.push(Hit::new(
                    target,
                    format!("{} {}", u.first_name, u.last_name),
                    handles(u.usernames.as_ref()),
                ));
            }
        }
        match kind {
            All | Messages => {
                let e::FoundMessages::FoundMessages(batch) =
                    td::search_messages(None, text, req.cursor, LIMIT, None, None, 0, 0, id)
                        .await
                        .map_err(|_| FAILED)?;
                page.next = batch.next_offset;
                page.hits
                    .extend(batch.messages.into_iter().map(|m| self.message_hit(s, m)));
            }
            History => {
                let cursor = req.cursor.parse().unwrap_or_default();
                let e::FoundChatMessages::FoundChatMessages(batch) = td::search_chat_messages(
                    room.ok_or(DENIED)?,
                    None,
                    text,
                    None,
                    cursor,
                    0,
                    LIMIT,
                    None,
                    id,
                )
                .await
                .map_err(|_| FAILED)?;
                if batch.next_from_message_id != 0 && batch.next_from_message_id != cursor {
                    page.next = batch.next_from_message_id.to_string();
                }
                page.hits
                    .extend(batch.messages.into_iter().map(|m| self.message_hit(s, m)));
            }
            Folders => return Ok(self.folder_page(s)),
            Contacts => {}
            Members | Admins | Banned => {
                let chat = room.ok_or(DENIED)?;
                let group = self.chats.get(&chat).ok_or(DENIED)?;
                let members = if let e::ChatType::Supergroup(g) = &group.r#type {
                    let filter = match kind {
                        Admins => e::SupergroupMembersFilter::Administrators,
                        Banned => {
                            e::SupergroupMembersFilter::Banned(t::SupergroupMembersFilterBanned {
                                query: String::new(),
                            })
                        }
                        _ => e::SupergroupMembersFilter::Recent,
                    };
                    td::get_supergroup_members(g.supergroup_id, Some(filter), offset, LIMIT, id)
                        .await
                } else {
                    let filter = match kind {
                        Admins => e::ChatMembersFilter::Administrators,
                        Banned => e::ChatMembersFilter::Banned,
                        _ => e::ChatMembersFilter::Members,
                    };
                    td::search_chat_members(chat, String::new(), LIMIT, Some(filter), id).await
                };
                let e::ChatMembers::ChatMembers(batch) = members.map_err(|_| DENIED)?;
                if matches!(group.r#type, e::ChatType::Supergroup(_)) {
                    page.advance(offset, batch.members.len(), batch.total_count);
                }
                for member in batch.members {
                    let role = match member.status {
                        e::ChatMemberStatus::Administrator(_) | e::ChatMemberStatus::Creator(_) => {
                            "admin"
                        }
                        e::ChatMemberStatus::Banned(_) => "banned",
                        _ => "member",
                    };
                    page.hits
                        .push(self.person(s, kind, member.member_id, role, id).await);
                }
            }
            Blocked => {
                let e::MessageSenders::MessageSenders(batch) =
                    td::get_blocked_message_senders(e::BlockList::Main, offset, LIMIT, id)
                        .await
                        .map_err(|_| DENIED)?;
                page.advance(offset, batch.senders.len(), batch.total_count);
                for who in batch.senders {
                    page.hits
                        .push(self.person(s, kind, who, "blocked", id).await);
                }
            }
            Emoji => {
                let e::EmojiKeywords::EmojiKeywords(batch) = td::search_emojis(text, vec![], id)
                    .await
                    .map_err(|_| FAILED)?;
                for item in batch.emoji_keywords {
                    page.hits.push(Hit::new(
                        Target::Emoji(item.emoji.clone()),
                        format!("{} {}", item.emoji, item.keyword),
                        "Telegram",
                    ));
                }
            }
            Stickers => {
                let recent = text.is_empty();
                let e::Stickers::Stickers(batch) = if recent {
                    td::get_recent_stickers(false, id).await
                } else {
                    td::search_stickers(
                        e::StickerType::Regular,
                        String::new(),
                        text,
                        vec![],
                        offset,
                        LIMIT,
                        id,
                    )
                    .await
                }
                .map_err(|_| FAILED)?;
                if !recent && batch.stickers.len() == LIMIT as usize {
                    page.next = (offset + LIMIT).to_string();
                }
                let mut packs = BTreeMap::new();
                for sticker in batch.stickers {
                    let pack = match packs.entry(sticker.set_id) {
                        std::collections::btree_map::Entry::Vacant(slot) => {
                            slot.insert(match td::get_sticker_set_name(sticker.set_id, id).await {
                                Ok(e::Text::Text(t)) => t.text,
                                Err(_) => sticker.set_id.to_string(),
                            })
                        }
                        std::collections::btree_map::Entry::Occupied(slot) => slot.into_mut(),
                    };
                    let mut h = Hit::new(
                        Target::Item(s, kind, sticker.id.to_string()),
                        format!("{} Sticker", sticker.emoji),
                        pack.clone(),
                    );
                    h.pack = pack.clone();
                    if recent {
                        h.flags = "recent".into();
                    }
                    page.hits.push(h);
                }
            }
            Gifs => {
                let e::Animations::Animations(batch) =
                    td::get_saved_animations(id).await.map_err(|_| FAILED)?;
                for gif in batch.animations {
                    page.hits.push(Hit::new(
                        Target::Item(s, kind, gif.animation.remote.unique_id),
                        if gif.file_name.is_empty() {
                            "GIF".into()
                        } else {
                            gif.file_name
                        },
                        format!("Saved GIF · {} s", gif.duration),
                    ));
                }
            }
            Chats | Saved => {}
        }
        Ok(page)
    }

    async fn person(
        &self,
        s: Session,
        kind: Scope,
        who: e::MessageSender,
        role: &str,
        id: i32,
    ) -> Hit {
        let (key, mut title, mut handle) = self.sender(&who);
        if let e::MessageSender::User(u) = who
            && !self.users.contains_key(&u.user_id)
            && let Ok(e::User::User(user)) = td::get_user(u.user_id, id).await
        {
            title = format!("{} {}", user.first_name, user.last_name);
            handle = handles(user.usernames.as_ref());
        }
        let mut h = Hit::new(
            Target::Item(s, kind, key),
            title,
            format!("{role} · {handle}"),
        );
        h.role = role.into();
        h
    }
}
impl Page {
    fn advance(&mut self, offset: i32, len: usize, total: i32) {
        let after = offset + len as i32;
        if len > 0 && after < total {
            self.next = after.to_string();
        }
    }
}

fn set_membership(folder: &mut t::ChatFolder, chat: i64, include: bool) {
    folder.included_chat_ids.retain(|v| *v != chat);
    folder.excluded_chat_ids.retain(|v| *v != chat);
    folder.pinned_chat_ids.retain(|v| *v != chat);
    if include {
        folder.included_chat_ids.push(chat);
    } else if !folder.is_shareable
        && (folder.include_contacts
            || folder.include_non_contacts
            || folder.include_bots
            || folder.include_groups
            || folder.include_channels)
    {
        folder.excluded_chat_ids.push(chat);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_membership_preserves_unrelated_pins_and_dynamic_rules() {
        let mut f = t::ChatFolder {
            include_groups: true,
            pinned_chat_ids: vec![10, 11],
            included_chat_ids: vec![2],
            excluded_chat_ids: vec![5],
            ..Default::default()
        };
        set_membership(&mut f, 10, false);
        assert_eq!(f.pinned_chat_ids, [11]);
        assert_eq!(f.excluded_chat_ids, [5, 10]);
        set_membership(&mut f, 10, true);
        assert_eq!(f.excluded_chat_ids, [5]);
        assert_eq!(f.included_chat_ids, [2, 10]);
        assert!(f.include_groups);
    }
}
