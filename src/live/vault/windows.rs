//! Windows Credential Manager limits a credential to 2560 bytes. Store only
//! the original random key and folder there for Matrix. Token refresh replaces
//! a single authenticated file in that folder, never the keyring credential.
use super::*;
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, Generate, KeyInit},
};
use std::{io::Write, path::Path};
use zeroize::Zeroizing;

const INVALID: &str = "Cannot read the saved Windows session";
const WRITE: &str = "Cannot save the Windows session";
const FILE: &str = "matrix-session.v1";

fn cipher(key: &str) -> XChaCha20Poly1305 {
    let derived = Zeroizing::new(blake3::derive_key("uvvy/matrix/session/v1", key.as_bytes()));
    XChaCha20Poly1305::new((&*derived).into())
}

pub(super) fn write(dir: &Path, key: &str, server: &str, session: &str) -> Result<()> {
    let nonce = XNonce::generate();
    let data = Zeroizing::new(serde_json::to_vec(&(server, session)).map_err(|_| WRITE)?);
    let sealed = cipher(key)
        .encrypt(&nonce, data.as_slice())
        .map_err(|_| WRITE)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| WRITE)?;
    tmp.write_all(&nonce)
        .and_then(|_| tmp.write_all(&sealed))
        .map_err(|_| WRITE)?;
    tmp.as_file().sync_all().map_err(|_| WRITE)?;
    tmp.persist(dir.join(FILE)).map_err(|_| WRITE)?;
    Ok(())
}

pub(super) fn read(dir: &Path, key: &str) -> Result<Option<(String, String)>> {
    let record = match std::fs::read(dir.join(FILE)) {
        Ok(record) => record,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(INVALID),
    };
    let (nonce, body) = record.split_at_checked(24).ok_or(INVALID)?;
    let plaintext = Zeroizing::new(
        cipher(key)
            .decrypt(nonce.try_into().map_err(|_| INVALID)?, body)
            .map_err(|_| INVALID)?,
    );
    serde_json::from_slice(&plaintext)
        .map(Some)
        .map_err(|_| INVALID)
}

#[cfg(test)]
#[test]
fn large_session_refresh_is_private_and_rejects_bad_records() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let server = "https://matrix.invalid";
    let token = "synthetic-token".repeat(600);
    assert!(read(dir, "key").unwrap().is_none());
    write(dir, "key", server, &token).unwrap();
    assert!(read(dir, "key").unwrap().unwrap().1 == token);
    let bytes = std::fs::read(dir.join(FILE)).unwrap();
    assert!(!bytes.windows(15).any(|window| window == b"synthetic-token"));
    assert!(read(dir, "other-key").is_err());
    write(dir, "key", server, "second token").unwrap();
    assert!(read(dir, "key").unwrap().unwrap().1 == "second token");
    std::fs::write(dir.join(FILE), [0u8; 10]).unwrap();
    assert!(read(dir, "key").is_err());
}
