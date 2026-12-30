//! The OS credential store protects the login and random SDK database key.
//! A new login after logout receives a new database directory.
use super::*;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

#[cfg(any(windows, test))]
mod windows;

#[derive(Serialize, Deserialize)]
pub struct Vault {
    #[serde(skip)]
    account: Option<AccountId>,
    folder: uuid::Uuid,
    pub key: String,
    pub server: Option<String>,
    pub session: Option<String>,
}

impl Drop for Vault {
    fn drop(&mut self) {
        self.key.zeroize();
        self.session.zeroize();
    }
}

const LOCKED: &str = "Unlock the system credential store and try again";

#[cfg(not(test))]
fn entry(id: AccountId) -> Result<keyring::Entry> {
    keyring::Entry::new(
        if id.adapter == "telegram" {
            "uvvy.grammers.v1"
        } else {
            "uvvy.sessions.v1"
        },
        &format!("{}-{}", id.adapter, id.local),
    )
    .map_err(|_| LOCKED)
}

// Even tests which mount a complete live window must never access the desktop keyring.
#[cfg(test)]
fn entry(_: AccountId) -> Result<keyring::Entry> {
    Ok(keyring::Entry::new_with_credential(Box::new(
        keyring::mock::MockCredential::default(),
    )))
}

impl Vault {
    pub fn namespace(&self) -> String {
        self.folder.simple().to_string()
    }
    pub async fn open(account: AccountId, restore_only: bool) -> Result<Option<Self>> {
        tokio::task::spawn_blocking(move || Self::load(&entry(account)?, account, restore_only))
            .await
            .map_err(|_| LOCKED)?
    }

    fn load(item: &keyring::Entry, account: AccountId, restore_only: bool) -> Result<Option<Self>> {
        match item.get_password() {
            Ok(value) => {
                let mut data: Self = serde_json::from_str(&Secret::new(value))
                    .map_err(|_| "Cannot read the saved session")?;
                data.account = Some(account);
                // A cancelled first login must not trigger a new login on startup.
                if account.adapter == "telegram" && restore_only && data.session.is_none() {
                    return Ok(None);
                }
                if account.adapter == "matrix" {
                    #[cfg(all(windows, not(test)))]
                    if let Some((server, session)) = windows::read(&data.path()?, &data.key)? {
                        data.server = Some(server);
                        data.session = Some(session);
                    }
                    match (&data.server, &data.session) {
                        (None, None) if restore_only => return Ok(None),
                        (Some(_), None) | (None, Some(_)) => {
                            return Err("Incomplete Matrix session");
                        }
                        _ => {}
                    }
                }
                Ok(Some(data))
            }
            Err(keyring::Error::NoEntry) if restore_only => Ok(None),
            Err(keyring::Error::NoEntry) => {
                let data = Self {
                    account: Some(account),
                    folder: uuid::Uuid::new_v4(),
                    key: format!(
                        "{}{}",
                        uuid::Uuid::new_v4().simple(),
                        uuid::Uuid::new_v4().simple()
                    ),
                    server: None,
                    session: None,
                };
                item.set_password(&data.encoded()?).map_err(|_| LOCKED)?;
                Ok(Some(data))
            }
            Err(_) => Err(LOCKED),
        }
    }

    fn encoded(&self) -> Result<Secret> {
        serde_json::to_string(self)
            .map(Secret::new)
            .map_err(|_| LOCKED)
    }
    pub async fn save(&self) -> Result<()> {
        let id = self.account.ok_or(LOCKED)?;
        #[cfg(all(windows, not(test)))]
        if id.adapter == "matrix" {
            let path = self.path()?;
            let key = Secret::new(self.key.clone());
            let session = Secret::new(self.session.clone().ok_or("Missing Matrix session")?);
            let server = self.server.clone().ok_or("Missing Matrix server")?;
            return tokio::task::spawn_blocking(move || {
                windows::write(&path, &key, &server, &session)
            })
            .await
            .map_err(|_| LOCKED)?;
        }
        let value = self.encoded()?;
        tokio::task::spawn_blocking(move || entry(id)?.set_password(&value).map_err(|_| LOCKED))
            .await
            .map_err(|_| LOCKED)?
    }
    pub async fn clear(&self) -> Result<()> {
        let id = self.account.ok_or(LOCKED)?;
        tokio::task::spawn_blocking(move || entry(id)?.delete_credential().map_err(|_| LOCKED))
            .await
            .map_err(|_| LOCKED)?
    }
    pub fn path(&self) -> Result<PathBuf> {
        let path = data_dir()?
            .join("sessions")
            .join(self.folder.simple().to_string());
        let mut dirs = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dirs.mode(0o700);
        }
        dirs.recursive(true)
            .create(&path)
            .map_err(|_| "Could not open private account directory")?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_neither_creates_empty_slots_nor_replaces_unavailable_credentials() {
        let account = ACCOUNTS[1];
        let item = entry(account).unwrap();
        assert!(Vault::load(&item, account, true).unwrap().is_none());
        assert!(matches!(item.get_password(), Err(keyring::Error::NoEntry)));
        item.set_password("unreadable").unwrap();
        let mock: &keyring::mock::MockCredential = item.get_credential().downcast_ref().unwrap();
        mock.set_error(keyring::Error::NoStorageAccess(Box::new(
            std::io::Error::other("locked"),
        )));
        assert!(matches!(Vault::load(&item, account, true), Err(LOCKED)));
        assert!(Vault::load(&item, account, true).is_err());
        assert_eq!(item.get_password().unwrap(), "unreadable");
    }

    #[test]
    fn restart_reuses_telegram_database_and_requires_completed_matrix_login() {
        for account in ACCOUNTS {
            let item = entry(account).unwrap();
            let mut first = Vault::load(&item, account, false).unwrap().unwrap();
            if account.adapter == "matrix" {
                assert!(Vault::load(&item, account, true).unwrap().is_none());
                first.server = Some("https://example.invalid".into());
                item.set_password(&first.encoded().unwrap()).unwrap();
                assert!(Vault::load(&item, account, true).is_err());
                first.session = Some("synthetic".into());
                item.set_password(&first.encoded().unwrap()).unwrap();
            }
            if account.adapter == "telegram" {
                assert!(Vault::load(&item, account, true).unwrap().is_none());
                first.session = Some("grammers-v1".into());
                item.set_password(&first.encoded().unwrap()).unwrap();
            }
            let saved = item.get_password().unwrap();
            let restored = Vault::load(&item, account, true).unwrap().unwrap();
            assert_eq!(first.namespace(), restored.namespace());
            assert!(first.key == restored.key && first.session == restored.session);
            assert!(item.get_password().unwrap() == saved);
            item.delete_credential().unwrap();
            assert!(Vault::load(&item, account, true).unwrap().is_none());
        }
    }
}
