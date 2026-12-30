use std::{env, time::Duration};

use kelson_jsonrpc::{Connection, serde::Deserialize, websocket};
use tokio::time::timeout;

/// Result of `status`.
#[derive(Deserialize)]
#[serde(crate = "kelson_jsonrpc::serde")]
struct Status {
    name: String,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    const EXCHANGE_LIMIT: Duration = Duration::from_secs(5);

    let port: u16 = env::args().nth(1).ok_or("pass the server port")?.parse()?;
    let url = format!("ws://127.0.0.1:{port}/");

    timeout(EXCHANGE_LIMIT, async {
        let socket = websocket::connect(url).await?;
        let client = Connection::from_websocket(socket)?;
        let status: Status = client.call("status", ()).await?;
        println!("{}", status.name);
        client.shutdown().await?;

        Ok(())
    })
    .await?
}
