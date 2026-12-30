//! One transactional database per Telegram slot. The key stays in the system credential store.
//! Lookups use opaque keys and bind each encrypted value to its record name.
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, Generate, KeyInit, Payload},
};
use grammers_session::{BoxFuture, Session, SessionData, types::*};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{self, Result},
    path::Path,
    sync::Arc,
};
use zeroize::Zeroizing;

const DATA: TableDefinition<&[u8], &[u8]> = TableDefinition::new("telegram_v1");
#[derive(Clone)]
pub(super) struct Store {
    db: Arc<Database>,
    cursors: Arc<std::sync::Mutex<UpdatesState>>,
    cipher: Arc<XChaCha20Poly1305>,
    index: Arc<Zeroizing<[u8; 32]>>,
}
fn invalid(_: impl std::fmt::Display) -> io::Error {
    io::Error::other("Telegram database unavailable or invalid")
}
impl Store {
    pub fn open(path: &Path, key: &str) -> Result<Self> {
        let encryption =
            Zeroizing::new(blake3::derive_key("uvvy/telegram/data/v1", key.as_bytes()));
        let db = Database::create(path).map_err(invalid)?;
        let store = Self {
            db: Arc::new(db),
            cursors: Default::default(),
            cipher: Arc::new(XChaCha20Poly1305::new((&*encryption).into())),
            index: Arc::new(Zeroizing::new(blake3::derive_key(
                "uvvy/telegram/index/v1",
                key.as_bytes(),
            ))),
        };
        let tx = store.db.begin_write().map_err(invalid)?;
        {
            let mut table = tx.open_table(DATA).map_err(invalid)?;
            let (id, record) = store.seal("version", &1u8)?;
            // The header needs a fixed location so a wrong key cannot make an
            // existing store look like a brand-new one.
            let header = b"format".as_slice();
            if let Some(existing) = table.get(header).map_err(invalid)? {
                if store.decode::<u8>(&id, existing.value())? != 1 {
                    return Err(invalid("version"));
                }
            } else {
                if table.iter().map_err(invalid)?.next().is_some() {
                    return Err(invalid("missing header"));
                }
                table.insert(header, record.as_slice()).map_err(invalid)?;
            }
        }
        tx.commit().map_err(invalid)?;
        *store.cursors.lock().map_err(invalid)? = store.get("updates")?.unwrap_or_default();
        Ok(store)
    }
    fn id(&self, name: &str) -> [u8; 32] {
        *blake3::keyed_hash(&self.index, name.as_bytes()).as_bytes()
    }
    fn seal<T: Serialize>(&self, name: &str, value: &T) -> Result<([u8; 32], Vec<u8>)> {
        let id = self.id(name);
        let nonce = XNonce::generate();
        let mut record = nonce.to_vec();
        let bytes = Zeroizing::new(serde_json::to_vec(value).map_err(invalid)?);
        record.extend(
            self.cipher
                .encrypt(
                    &nonce,
                    Payload {
                        msg: &bytes,
                        aad: &id,
                    },
                )
                .map_err(invalid)?,
        );
        Ok((id, record))
    }
    fn decode<T: DeserializeOwned>(&self, id: &[u8], record: &[u8]) -> Result<T> {
        let (nonce, msg) = record
            .split_at_checked(24)
            .ok_or_else(|| invalid("record"))?;
        let plain = Zeroizing::new(
            self.cipher
                .decrypt(nonce.try_into().map_err(invalid)?, Payload { msg, aad: id })
                .map_err(invalid)?,
        );
        serde_json::from_slice(&plain).map_err(invalid)
    }
    pub fn get<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let id = self.id(name);
        let tx = self.db.begin_read().map_err(invalid)?;
        let table = tx.open_table(DATA).map_err(invalid)?;
        table
            .get(id.as_slice())
            .map_err(invalid)?
            .map(|v| self.decode(&id, v.value()))
            .transpose()
    }
    pub async fn put<T: Serialize + Sync>(&self, name: &str, value: &T) -> Result<()> {
        let (id, record) = self.seal(name, value)?;
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let tx = db.begin_write().map_err(invalid)?;
            tx.open_table(DATA)
                .map_err(invalid)?
                .insert(id.as_slice(), record.as_slice())
                .map_err(invalid)?;
            tx.commit().map_err(invalid)
        })
        .await
        .map_err(invalid)?
    }
}
impl Session for Store {
    type Error = io::Error;
    fn home_dc_id(&self) -> Result<i32> {
        Ok(self
            .get("home")?
            .unwrap_or_else(|| SessionData::default().home_dc))
    }
    fn set_home_dc_id(&self, id: i32) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move { self.put("home", &id).await })
    }
    fn dc_option(&self, id: i32) -> Result<Option<DcOption>> {
        Ok(self
            .get(&format!("dc/{id}"))?
            .or_else(|| SessionData::default().dc_options.remove(&id)))
    }
    fn set_dc_option(&self, dc: &DcOption) -> BoxFuture<'_, Result<()>> {
        let dc = dc.clone();
        Box::pin(async move { self.put(&format!("dc/{}", dc.id), &dc).await })
    }
    fn peer(&self, id: PeerId) -> BoxFuture<'_, Result<Option<PeerInfo>>> {
        Box::pin(async move { self.get(&format!("peer/{id}")) })
    }
    fn cache_peer(&self, peer: PeerInfo) -> BoxFuture<'_, Result<()>> {
        self.cache_peers(vec![peer])
    }
    fn cache_peers(&self, peers: Vec<PeerInfo>) -> BoxFuture<'_, Result<()>> {
        let store = self.clone();
        Box::pin(async move {
            if peers.is_empty() {
                return Ok(());
            }
            tokio::task::spawn_blocking(move || {
                let tx = store.db.begin_write().map_err(invalid)?;
                {
                    let mut table = tx.open_table(DATA).map_err(invalid)?;
                    for p in peers {
                        let name = format!("peer/{}", p.id());
                        let id = store.id(&name);
                        let p = if let Some(row) = table.get(id.as_slice()).map_err(invalid)? {
                            let mut prev = store.decode::<PeerInfo>(&id, row.value())?;
                            if prev == p || !prev.extend_info(&p) {
                                continue;
                            }
                            prev
                        } else {
                            p
                        };
                        if matches!(
                            p,
                            PeerInfo::User {
                                is_self: Some(true),
                                ..
                            }
                        ) {
                            let (k, v) =
                                store.seal(&format!("peer/{}", PeerId::self_user()), &p)?;
                            table.insert(k.as_slice(), v.as_slice()).map_err(invalid)?;
                        }
                        let (_, record) = store.seal(&name, &p)?;
                        table
                            .insert(id.as_slice(), record.as_slice())
                            .map_err(invalid)?;
                    }
                }
                tx.commit().map_err(invalid)
            })
            .await
            .map_err(invalid)?
        })
    }
    fn updates_state(&self) -> BoxFuture<'_, Result<UpdatesState>> {
        Box::pin(async move { Ok(self.cursors.lock().map_err(invalid)?.clone()) })
    }
    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            // Dialog enumeration supplies the current head of every channel.
            // Keep the last applied cursor on restart so catch-up can fill gaps.
            // Persist a single checkpoint once Grammers has processed updates.
            if let UpdateState::Channel { id, pts } = update {
                let mut state = self.cursors.lock().map_err(invalid)?;
                if !state.channels.iter().any(|c| c.id == id) {
                    state.channels.push(ChannelState { id, pts });
                }
                return Ok(());
            }
            let mut state = self.updates_state().await?;
            match update {
                UpdateState::All(s) => state = s,
                UpdateState::Primary { pts, date, seq } => {
                    state.pts = pts;
                    state.date = date;
                    state.seq = seq;
                }
                UpdateState::Secondary { qts } => state.qts = qts,
                UpdateState::Channel { .. } => unreachable!(),
            }
            self.put("updates", &state).await?;
            *self.cursors.lock().map_err(invalid)? = state;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn session_and_history_reopen_only_with_their_own_key() {
        let path = std::env::temp_dir().join(format!("uvvy-{}.redb", uuid::Uuid::new_v4()));
        let store = Store::open(&path, "mock key").unwrap();
        store.set_home_dc_id(3).await.unwrap();
        let mut dc = store.dc_option(3).unwrap().unwrap();
        dc.auth_key = Some([41; 256]);
        store.set_dc_option(&dc).await.unwrap();
        store
            .set_update_state(UpdateState::Channel { id: 8, pts: 44 })
            .await
            .unwrap();
        let me = PeerInfo::User {
            id: 17,
            auth: Some(PeerAuth::default()),
            is_self: Some(true),
            bot: Some(false),
        };
        store.cache_peer(me.clone()).await.unwrap();
        store
            .set_update_state(UpdateState::All(store.updates_state().await.unwrap()))
            .await
            .unwrap();
        store.put("chat/42", &"synthetic message").await.unwrap();
        drop(store);
        let bytes = std::fs::read(&path).unwrap();
        for needle in ["synthetic message", "chat/42", "2929292929292929"] {
            assert!(!bytes.windows(needle.len()).any(|s| s == needle.as_bytes()));
        }
        assert!(Store::open(&path, "other key").is_err());
        let store = Store::open(&path, "mock key").unwrap();
        assert_eq!(store.peer(PeerId::self_user()).await.unwrap(), Some(me));
        store
            .set_update_state(UpdateState::Channel { id: 8, pts: 66 })
            .await
            .unwrap();
        assert_eq!(store.home_dc_id().unwrap(), 3);
        assert_eq!(store.dc_option(3).unwrap().unwrap(), dc);
        assert_eq!(store.updates_state().await.unwrap().channels[0].pts, 44);
        assert_eq!(
            store.get::<String>("chat/42").unwrap().unwrap(),
            "synthetic message"
        );
        drop(store);
        std::fs::remove_file(path).unwrap();
    }
}
