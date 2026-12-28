use super::*;
use matrix_sdk::{
    authentication::{
        AuthSession,
        matrix::MatrixSession,
        oauth::{
            OAuthSession,
            registration::{ApplicationType, ClientMetadata, Localized, OAuthGrantType},
        },
    },
    ruma::{ServerName, api::client::session::get_login_types::v3::LoginType, serde::Raw},
};
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Serialize, Deserialize)]
enum Saved {
    Matrix(MatrixSession),
    OAuth(Box<OAuthSession>),
}

pub async fn save(client: &Client, vault: &mut vault::Vault) -> Result<()> {
    let session = match client.session() {
        Some(AuthSession::Matrix(s)) => Saved::Matrix(s),
        Some(AuthSession::OAuth(s)) => Saved::OAuth(s),
        _ => return Err("Missing Matrix session"),
    };
    vault.session =
        Some(serde_json::to_string(&session).map_err(|_| "Cannot save Matrix session")?);
    vault.save().await
}

fn https(input: &str) -> Result<Url> {
    Url::parse(input)
        .ok()
        .filter(|url| {
            url.scheme() == "https"
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
        })
        .ok_or("Expected an HTTPS URL")
}

fn browser(target: &str) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let url = https(target).map_err(std::io::Error::other)?;
    let mut child = Command::new("xdg-open")
        .arg(url.as_str())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

// The callback listener belongs to this attempt. Only the SDK may redeem
// the code, after validating its state and PKCE binding.
async fn oauth(client: &Client) -> Result<()> {
    let failure = "Matrix OAuth failed. Check client registration and try again.";
    let homepage = std::env::var("UVVY_CLIENT_URI")
        .map_err(|_| "Set UVVY_CLIENT_URI to the application's HTTPS homepage for OAuth")?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|_| failure)?;
    let path = format!("/{}", uuid::Uuid::new_v4().simple());
    let redirect = Url::parse(&format!(
        "http://{}{path}",
        listener.local_addr().map_err(|_| failure)?
    ))
    .map_err(|_| failure)?;
    let mut metadata = ClientMetadata::new(
        ApplicationType::Native,
        vec![OAuthGrantType::AuthorizationCode {
            redirect_uris: vec![redirect.clone()],
        }],
        Localized::new(https(&homepage)?, []),
    );
    metadata.client_name = Some(Localized::new("Uvvy".into(), []));
    let registration = Raw::new(&metadata).map_err(|_| failure)?;
    let oauth = client.oauth();
    let data = oauth
        .login(redirect.clone(), None, Some(registration.into()), None)
        .build()
        .await
        .map_err(|_| failure)?;
    let (tx, mut rx) = mpsc::channel(1);
    let router = axum::Router::new().route(
        &path,
        axum::routing::get(move |axum::extract::RawQuery(query)| async move {
            if let Some(q) = query {
                let _ = tx.try_send(q);
            }
            "Return to Uvvy to check sign-in."
        }),
    );
    browser(data.url.as_str()).map_err(|_| "Could not open browser")?;
    let mut callback = redirect;
    tokio::select! {
        _=axum::serve(listener,router)=>return Err(failure),
        query=rx.recv()=>callback.set_query(Some(&query.ok_or(failure)?)),
    }
    oauth
        .finish_login(callback.into())
        .await
        .map_err(|_| failure)
}

#[derive(Default)]
struct Methods {
    oauth: bool,
    sso: bool,
    password: bool,
}

async fn discover(client: &Client) -> Methods {
    let oauth_api = client.oauth();
    let native_api = client.matrix_auth();
    let (oauth, native) = tokio::join!(oauth_api.server_metadata(), native_api.get_login_types());
    let mut methods = Methods {
        oauth: oauth.is_ok(),
        ..Methods::default()
    };
    if let Ok(result) = native {
        for flow in result.flows {
            match flow {
                LoginType::Password(_) => methods.password = true,
                LoginType::Sso(_) => methods.sso = true,
                _ => {}
            }
        }
    }
    methods
}

async fn login(client: &Client, sink: &Sink, username: Option<String>) -> Result<()> {
    let methods = discover(client).await;
    let mut choices = Vec::new();
    if methods.oauth && std::env::var("UVVY_CLIENT_URI").is_ok_and(|s| https(&s).is_ok()) {
        choices.push(Method::OAuth);
    }
    if methods.sso {
        choices.push(Method::Sso);
    }
    if methods.password {
        choices.push(Method::Password);
    }
    if choices.is_empty() {
        return Err(if methods.oauth {
            "This server needs browser login. Configure UVVY_CLIENT_URI with Uvvy’s HTTPS homepage."
        } else {
            "No supported sign-in method found. Check your Matrix server."
        });
    }
    let choice = sink.choose(choices).await?;
    let auth = client.matrix_auth();
    match choice {
        Method::OAuth => {
            sink.emit(Notice::Status(
                "Complete sign-in in your browser, then return to Uvvy.",
            ))
            .await?;
            oauth(client).await?
        }
        Method::Sso => {
            sink.emit(Notice::Status(
                "Complete single sign-on in your browser, then return to Uvvy.",
            ))
            .await?;
            auth.login_sso(|url| async move {
                browser(&url)?;
                Ok(())
            })
            .initial_device_display_name("Uvvy")
            .await
            .map_err(|_| "Matrix SSO failed")?;
        }
        Method::Password => {
            let user = match username {
                Some(name) => Secret::new(name),
                None => {
                    sink.input(
                        "Matrix username",
                        false,
                        "Enter your account name on this server, for example alice.",
                    )
                    .await?
                }
            };
            let password = sink
                .input(
                    "Matrix password",
                    true,
                    "Enter the password for your Matrix account. Keep your recovery key separate.",
                )
                .await?;
            auth.login_username(user.as_str(), &password)
                .initial_device_display_name("Uvvy")
                .send()
                .await
                .map_err(|_| "Matrix sign-in failed")?;
        }
    }
    Ok(())
}

fn account(input: &str) -> Result<(String, Option<String>)> {
    let input = input.trim();
    if input.starts_with('@') {
        let id = matrix_sdk::ruma::UserId::parse(input)
            .map_err(|_| "Enter the full Matrix ID, for example @alice:matrix.org")?;
        Ok((
            id.server_name().to_string(),
            Some(id.localpart().to_owned()),
        ))
    } else {
        Ok((input.to_owned(), None))
    }
}

type Changes = tokio::sync::broadcast::Receiver<SessionChange>;

async fn restore(client: &Client, session: &str) -> Result<Changes> {
    // SDK initialization can already issue authenticated requests.
    let changes = client.subscribe_to_session_changes();
    let session =
        match serde_json::from_str::<Saved>(session).map_err(|_| "Unreadable Matrix session")? {
            Saved::Matrix(s) => AuthSession::Matrix(s),
            Saved::OAuth(s) => AuthSession::OAuth(s),
        };
    client
        .restore_session(session)
        .await
        .map_err(|_| "Could not restore Matrix session")?;
    Ok(changes)
}

pub async fn connect(sink: &Sink, vault: &mut vault::Vault) -> Result<(Client, Changes)> {
    let (server, username) = match &vault.server {
        Some(server) => (server.clone(), None),
        None => {
            let input=sink.input(
                "Matrix ID or server",
                false,
                "Enter your full ID, for example @alice:matrix.org, or just the server name, matrix.org. An HTTPS homeserver URL also works.",
            ).await?;
            account(&input)?
        }
    };
    sink.emit(Notice::Status(
        "Checking the Matrix server and its sign-in methods…",
    ))
    .await?;
    let builder = Client::builder();
    let builder = if server.contains("://") {
        let url = https(&server)?;
        if url.query().is_some() {
            return Err("Remove query parameters from the homeserver URL");
        }
        builder.homeserver_url(url)
    } else {
        builder.server_name(&ServerName::parse(&server).map_err(|_| "Invalid Matrix server name")?)
    };
    let client = builder
        .sqlite_store(vault.path()?, Some(&vault.key))
        .handle_refresh_tokens()
        .build()
        .await
        .map_err(|_| "Cannot discover Matrix server or open the encrypted store")?;
    if client.homeserver().scheme() != "https" {
        return Err("Matrix requires an HTTPS homeserver");
    }
    let changes = if let Some(session) = &vault.session {
        restore(&client, session).await?
    } else {
        tokio::time::timeout(Duration::from_secs(300), login(&client, sink, username))
            .await
            .map_err(|_| "Matrix sign-in timed out")??;
        vault.server = Some(client.homeserver().to_string());
        save(&client, vault).await?;
        client.subscribe_to_session_changes()
    };
    Ok((client, changes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        http::{Method, StatusCode, Uri},
        response::{IntoResponse, Response},
    };
    use serde_json::json;

    async fn homeserver(method: Method, uri: Uri) -> Response {
        let path = uri.path();
        if path.ends_with("/thumbnail/localhost/preview") {
            return (
                [("content-type", "image/png")],
                include_bytes!("../../../assets/postcard.png").as_slice(),
            )
                .into_response();
        }
        let data = if path.ends_with("/versions") {
            json!({"versions":["v1.13"],"unstable_features":{"org.matrix.simplified_msc3575":true}})
        } else if path.ends_with("/login") && method == Method::GET {
            json!({"flows":[{"type":"m.login.password"},{"type":"m.login.sso"}]})
        } else if path.ends_with("/login") && method == Method::POST {
            json!({"user_id":"@test:localhost","access_token":"synthetic","device_id":"TEST"})
        } else if path.ends_with("/sync") {
            json!({"next_batch":"next","rooms":{"join":{"!joined:localhost":{
                "state":{"events":[
                    {"event_id":"$create","origin_server_ts":1,"sender":"@test:localhost","state_key":"","type":"m.room.create","content":{"creator":"@test:localhost","room_version":"10"}},
                    {"event_id":"$member","origin_server_ts":2,"sender":"@test:localhost","state_key":"@test:localhost","type":"m.room.member","content":{"membership":"join"}}
                ]},
                "timeline":{"events":[
                    {"event_id":"$image","origin_server_ts":2,"sender":"@test:localhost","type":"m.room.message","content":{"msgtype":"m.image","body":"Trail","url":"mxc://localhost/preview","info":{"w":480,"h":128,"mimetype":"image/png"}}},
                    {"event_id":"$hello","origin_server_ts":3,"sender":"@test:localhost","type":"m.room.message","content":{"msgtype":"m.text","body":"hello"}}
                ],"limited":false,"prev_batch":"older"}
            }},"invite":{"!local:localhost":{"invite_state":{"events":[
                {"type":"m.room.member","sender":"@other:localhost","state_key":"@test:localhost","content":{"membership":"invite"}},
                {"type":"m.room.name","sender":"@other:localhost","state_key":"","content":{"name":"Fixture room"}}
            ]}}}}})
        } else if path.ends_with("/user_directory/search") {
            json!({"limited":false,"results":(1..=7).map(|id|json!({"user_id":format!("@person{id}:localhost"),"display_name":"Person"})).collect::<Vec<_>>()})
        } else if path.ends_with("/keys/upload") {
            json!({"one_time_key_counts":{"signed_curve25519":50}})
        } else if path.ends_with("/keys/query") {
            json!({"device_keys":{},"failures":{}})
        } else if path.contains("/send/m.room.message/") {
            json!({"event_id":"$reply"})
        } else if path.ends_with("/whoami") {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"errcode":"M_UNKNOWN_TOKEN","error":"revoked"})),
            )
                .into_response();
        } else if path.ends_with("/messages") {
            json!({"chunk":[],"start":"older"})
        } else if path.ends_with("/logout") {
            json!({})
        } else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({"errcode":"M_NOT_FOUND","error":"Unknown endpoint"})),
            )
                .into_response();
        };
        Json(data).into_response()
    }

    #[test]
    fn matrix_id_selects_the_server_and_prefills_the_user() {
        assert_eq!(
            account("@alice:example.org:8448").unwrap(),
            ("example.org:8448".into(), Some("alice".into()))
        );
        assert_eq!(
            account(" https://server.invalid ").unwrap(),
            ("https://server.invalid".into(), None)
        );
        assert!(account("@alice").is_err());
    }

    #[tokio::test]
    async fn loopback_discovers_logs_in_restores_and_syncs_an_invitation() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().fallback(homeserver))
                .await
                .unwrap()
        });
        let flow = async {
            let client = Client::builder()
                .homeserver_url(&url)
                .build()
                .await
                .unwrap();
            let methods = discover(&client).await;
            assert!(methods.sso && methods.password && !methods.oauth);
            client
                .matrix_auth()
                .login_username("test", "synthetic")
                .send()
                .await
                .unwrap();
            let Some(AuthSession::Matrix(session)) = client.session() else {
                panic!()
            };
            let data = serde_json::to_string(&Saved::Matrix(session)).unwrap();
            let second = Client::builder()
                .homeserver_url(&url)
                .build()
                .await
                .unwrap();
            let mut session_changes = restore(&second, &data).await.unwrap();
            let (changed, _rx) = mpsc::channel(16);
            let mut state = State::new(changed);
            // The first sync can finish before the inbox task is polled.
            // A confirmed empty account should then open without a second sync.
            let (early, mut completed) = watch::channel(());
            early.send_replace(());
            drop(early);
            assert!(
                state
                    .initial_rooms(&second, &mut completed)
                    .await
                    .unwrap()
                    .is_empty()
            );
            let (refresh, mut changes) = watch::channel(());
            let list = {
                let initial = state.initial_rooms(&second, &mut changes);
                tokio::pin!(initial);
                assert!(futures_util::poll!(&mut initial).is_pending());
                second.sync_once(SyncSettings::default()).await.unwrap();
                refresh.send_replace(());
                initial.await.unwrap()
            };
            assert_eq!(list.len(), 2);
            // A restored inbox must also open when the homeserver is offline.
            let (offline, mut changes) = watch::channel(());
            drop(offline);
            assert_eq!(
                state
                    .initial_rooms(&second, &mut changes)
                    .await
                    .unwrap()
                    .len(),
                2
            );
            let rooms = second.rooms();
            assert_eq!(rooms.len(), 2);
            assert!(rooms.iter().any(|room| room.state() == RoomState::Invited));
            let joined = rooms
                .iter()
                .find(|room| room.state() == RoomState::Joined)
                .unwrap();
            let mut mailbox = syna::messaging::Looper::new(16, || {});
            let sink = Sink {
                session: Session {
                    account: ACCOUNTS[1],
                    generation: 1,
                },
                address: mailbox.messenger(),
            };
            let local = list
                .iter()
                .find(|room| room.access == Access::Member)
                .unwrap()
                .local;
            let request = search::Lookup {
                generation: 1,
                scope: search::Scope::Contacts,
                room: None,
                text: "person".into(),
                cursor: String::new(),
            };
            let people = state
                .lookup(&second, sink.session, request.clone())
                .await
                .unwrap();
            assert_eq!(people.hits.len(), 7);
            let history = search::Lookup {
                scope: search::Scope::History,
                room: Some(local),
                ..request
            };
            assert!(state.lookup(&second, sink.session, history).await.is_err());
            state.open(local, joined, &sink).await.unwrap();
            // The loopback server only provides the thumbnail. Accidentally
            // fetching the full image here must fail this test.
            struct Capture(Vec<Notice>);
            impl Handler<Mail> for Capture {
                fn handle(&mut self, message: Mail, _: &mut ()) {
                    if let Mail::Live(_, notice) = message {
                        self.0.push(*notice);
                    }
                }
            }
            let mut captured = Capture(vec![]);
            mailbox.dispatch(16, &mut captured, &mut ());
            let image = captured
                .0
                .iter()
                .find_map(|notice| match notice {
                    Notice::History { messages, .. } => messages.iter().find(|m| m.is_photo()),
                    _ => None,
                })
                .expect("image projected from Matrix timeline");
            assert_eq!(image.dimensions, Some((480, 128)));
            let id = image.id;
            let generation = PhotoTarget::Inline { id, serial: 1 };
            let (_stop, cancel) = oneshot::channel();
            state
                .command(
                    &second,
                    &sink,
                    Request::Photo(Photo {
                        room: local,
                        id,
                        generation,
                        cancel,
                    }),
                )
                .await
                .unwrap();
            while !mailbox.pending() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            mailbox.dispatch(16, &mut captured, &mut ());
            let Notice::Photo(token, result) = captured.0.pop().unwrap() else {
                panic!("missing preview")
            };
            assert_eq!(token, generation);
            let bitmap = result.unwrap();
            assert_eq!((bitmap.width, bitmap.height), (360, 96));

            let parent = state
                .events
                .intern(matrix_sdk::ruma::event_id!("$hello").to_owned());
            let mut queue = second.send_queue().subscribe();
            let tx = state
                .send(joined, local, "reply".to_owned(), Some(parent))
                .await
                .unwrap();
            state.pending.insert(tx, (local, 123));
            while !state.pending.is_empty() {
                state
                    .queue_update(queue.recv().await.unwrap().update, &sink)
                    .await
                    .unwrap();
            }
            assert!(
                state
                    .events
                    .handles
                    .contains_key(matrix_sdk::ruma::event_id!("$reply"))
            );
            // Refuse to send after a previously encrypted room reports plaintext.
            state.encrypted.insert(local);
            assert!(
                state
                    .send(joined, local, "blocked".into(), None)
                    .await
                    .is_err()
            );
            assert!(second.whoami().await.is_err());
            assert!(matches!(
                session_changes.recv().await,
                Ok(SessionChange::UnknownToken(_))
            ));
            client.logout().await.unwrap();
        };
        tokio::time::timeout(Duration::from_secs(25), Box::pin(flow))
            .await
            .unwrap();
        server.abort();
    }

    #[test]
    fn rejects_insecure_or_credential_bearing_server_urls() {
        assert!(https("http://server.invalid").is_err());
        assert!(https("https://user:pass@server.invalid").is_err());
        assert!(https("https://server.invalid").is_ok());
    }
}
