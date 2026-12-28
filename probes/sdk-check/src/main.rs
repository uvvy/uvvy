use std::collections::BTreeSet;
use tdlib_rs::{
    enums::{AuthorizationState as Auth, Update},
    functions as td,
};

async fn matrix(url: &str) {
    let client = matrix_sdk::Client::builder()
        .homeserver_url(url)
        .build()
        .await
        .unwrap();
    let flows = client.matrix_auth().get_login_types().await.unwrap();
    assert_eq!(flows.flows.len(), 1);
    assert!(client.user_id().is_none());
    println!("Matrix login discovery OK, logged out");
    let _ = std::any::type_name::<matrix_sdk_ui::Timeline>();
    let service = matrix_sdk_ui::RoomListService::new(client).await;
    println!("RoomListService before login: {:?}", service.err());
}

#[tokio::main]
async fn main() {
    let a = tdlib_rs::create_client();
    let b = tdlib_rs::create_client();
    assert_ne!(a, b);
    let pump = std::thread::spawn(move || {
        let mut closed = BTreeSet::new();
        let mut waiting = BTreeSet::new();
        while closed.len() < 2 {
            if let Some((Update::AuthorizationState(update), id)) = tdlib_rs::receive() {
                assert!(id == a || id == b);
                println!("client {} {:?}", id, update.authorization_state);
                match update.authorization_state {
                    Auth::WaitTdlibParameters => {
                        waiting.insert(id);
                    }
                    Auth::Closed => {
                        closed.insert(id);
                    }
                    _ => {}
                }
            }
        }
        assert_eq!(waiting, BTreeSet::from([a, b]));
    });
    let url = std::env::args().nth(1).unwrap();
    let (x, y, ()) = tokio::join!(
        td::get_authorization_state(a),
        td::get_authorization_state(b),
        matrix(&url)
    );
    assert!(matches!(x.unwrap(), Auth::WaitTdlibParameters));
    assert!(matches!(y.unwrap(), Auth::WaitTdlibParameters));
    td::close(a).await.unwrap();
    assert!(matches!(
        td::get_authorization_state(b).await.unwrap(),
        Auth::WaitTdlibParameters
    ));
    td::close(b).await.unwrap();
    pump.join().unwrap();
    println!("Independent cancellation and shutdown OK");
}
