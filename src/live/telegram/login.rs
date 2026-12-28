use super::*;
use grammers_client::{SignInError, client::PasswordToken};
use grammers_session::updates::UpdatesLike;
use tl::{
    enums::auth::LoginToken,
    functions::auth::{ExportLoginToken, ImportLoginToken},
};

#[derive(Clone, Copy)]
pub(crate) enum Login {
    Restore,
    Qr,
    Phone,
}

pub(crate) const SETUP: &str = "Configure Telegram app ID";
const INVALID: &str =
    "Check TELEGRAM_API_ID (positive number) and TELEGRAM_API_HASH (32 hex characters).";

fn parse_credentials(id: Option<&str>, hash: Option<&str>) -> Result<(i32, Secret)> {
    let id = id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(SETUP)?
        .parse::<i32>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or(INVALID)?;
    let hash = hash
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(SETUP)?;
    if hash.len() != 32 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(INVALID);
    }
    Ok((id, Secret::new(hash.to_owned())))
}

// Treat a runtime override as a pair, so an incomplete override cannot mix
// two different Telegram application registrations.
pub(crate) fn credentials() -> Result<(i32, Secret)> {
    let id = std::env::var("TELEGRAM_API_ID").ok();
    let hash = std::env::var("TELEGRAM_API_HASH").ok().map(Secret::new);
    #[cfg(embed_telegram)]
    if id.is_none() && hash.is_none() {
        return parse_credentials(
            Some(env!("TELEGRAM_API_ID")),
            Some(env!("TELEGRAM_API_HASH")),
        );
    }
    parse_credentials(id.as_deref(), hash.as_ref().map(|s| s.as_str()))
}

const FAILED: &str = "Telegram sign-in failed. Check your connection and try again.";
async fn password(client: &Client, sink: &Sink, mut token: PasswordToken) -> Result<()> {
    loop {
        let password = sink
            .ask("Telegram two-step verification password", true)
            .await?;
        match client.check_password(token, password.as_bytes()).await {
            Ok(_) => return Ok(()),
            Err(SignInError::InvalidPassword(retry)) => {
                token = retry;
                sink.emit(Notice::Status("Incorrect password. Try again."))
                    .await?;
            }
            Err(_) => return Err(FAILED),
        }
    }
}
async fn phone(client: &Client, sink: &Sink, hash: &str) -> Result<()> {
    let number = sink.input(
        "Phone number with country code",
        false,
        "Enter your Telegram number including + and country code. Telegram will send you a login code.",
    ).await?;
    let token = client
        .request_login_code(number.trim(), hash)
        .await
        .map_err(|_| FAILED)?;
    loop {
        let code = sink.ask("Telegram sign-in code", true).await?;
        match client.sign_in(&token, code.trim()).await {
            Ok(_) => return Ok(()),
            Err(SignInError::PasswordRequired(p)) => return password(client, sink, p).await,
            Err(SignInError::InvalidCode) => {
                sink.emit(Notice::Status("Invalid code. Try again."))
                    .await?
            }
            Err(_) => return Err(FAILED),
        }
    }
}
fn qr_link(token: &[u8]) -> Secret {
    Secret::new(format!(
        "tg://login?token={}",
        URL_SAFE_NO_PAD.encode(token)
    ))
}
fn accepted(update: UpdatesLike) -> bool {
    match update {
        UpdatesLike::Updates(e::Updates::UpdateShort(u)) => {
            matches!(u.update, e::Update::LoginToken)
        }
        UpdatesLike::Updates(e::Updates::Updates(u)) => {
            u.updates.iter().any(|u| matches!(u, e::Update::LoginToken))
        }
        UpdatesLike::Updates(e::Updates::Combined(u)) => {
            u.updates.iter().any(|u| matches!(u, e::Update::LoginToken))
        }
        _ => false,
    }
}
pub(super) async fn sign_in(
    client: &Client,
    store: &Store,
    updates: &mut mpsc::Receiver<UpdatesLike>,
    sink: &Sink,
    api: &(i32, Secret),
    method: Login,
) -> Result<()> {
    match method {
        Login::Restore => return Err("Telegram sign-in required. Choose QR code or phone number."),
        Login::Phone => return phone(client, sink, &api.1).await,
        Login::Qr => {}
    }
    sink.emit(Notice::Status("Requesting a QR code from Telegram…"))
        .await?;
    loop {
        let mut result = client
            .invoke(&ExportLoginToken {
                api_id: api.0,
                api_hash: api.1.to_string(),
                except_ids: vec![],
            })
            .await;
        if let Ok(LoginToken::MigrateTo(m)) = result {
            store.set_home_dc_id(m.dc_id).await.map_err(|_| DB)?;
            result = client.invoke(&ImportLoginToken { token: m.token }).await;
        }
        match result {
            Ok(LoginToken::Success(_)) => return Ok(()),
            Ok(LoginToken::Token(t)) => {
                let layers = qr::layers(&qr_link(&t.token))?;
                sink.emit(Notice::Prompt(Prompt::Scan(layers))).await?;
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                let wait = Duration::from_secs((t.expires as u64).saturating_sub(now).clamp(2, 60));
                let expiry = tokio::time::sleep(wait);
                tokio::pin!(expiry);
                loop {
                    tokio::select! {
                        _ = &mut expiry => break,
                        update = updates.recv() => {
                            if accepted(update.ok_or(FAILED)?) {
                                break;
                            }
                        }
                    }
                }
            }
            Err(err) if err.is("SESSION_PASSWORD_NEEDED") => {
                let info = client
                    .invoke(&tl::functions::account::GetPassword {})
                    .await
                    .map_err(|_| FAILED)?;
                return password(client, sink, PasswordToken::new(info.into())).await;
            }
            _ => return Err(FAILED),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(embed_telegram)]
    #[test]
    fn embedded_pair_works_without_runtime_environment() {
        assert!(
            parse_credentials(
                Some(env!("TELEGRAM_API_ID")),
                Some(env!("TELEGRAM_API_HASH"))
            )
            .is_ok()
        );
    }

    #[test]
    fn application_credentials_require_a_complete_valid_pair() {
        let hash = "a".repeat(32);
        assert!(parse_credentials(None, Some(&hash)).is_err());
        assert!(parse_credentials(Some("123"), None).is_err());
        assert!(parse_credentials(Some("-1"), Some(&hash)).is_err());
        assert!(parse_credentials(Some("123"), Some("wrong")).is_err());
        assert_eq!(parse_credentials(Some("123"), Some(&hash)).unwrap().0, 123);
    }
    #[test]
    fn qr_token_uses_unpadded_url_encoding() {
        assert_eq!(qr_link(&[251, 255]).as_str(), "tg://login?token=-_8");
    }

    #[test]
    fn qr_confirmation_ignores_unrelated_updates() {
        assert!(accepted(UpdatesLike::Updates(e::Updates::UpdateShort(
            t::UpdateShort {
                update: e::Update::LoginToken,
                date: 0
            }
        ))));
        assert!(!accepted(UpdatesLike::Updates(e::Updates::TooLong)));
    }
}
