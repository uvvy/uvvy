use grammers_client::{Client, SenderPool, session::storages::MemorySession};
use std::sync::Arc;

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
    let mut tasks = vec![];
    for _ in 0..2 {
        let SenderPool { runner, handle, .. } =
            SenderPool::new(Arc::new(MemorySession::default()), 1);
        tasks.push((Client::new(handle), tokio::spawn(runner.run())));
    }
    let (a, first) = tasks.pop().unwrap();
    a.disconnect();
    first.await.unwrap();
    assert!(!tasks[0].1.is_finished());
    let url = std::env::args().nth(1).unwrap();
    matrix(&url).await;
    let (b, second) = tasks.pop().unwrap();
    b.disconnect();
    second.await.unwrap();
    println!("Independent Rust Telegram clients stopped cleanly");
}
