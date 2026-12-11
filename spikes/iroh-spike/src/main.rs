use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use iroh::{
    Endpoint, EndpointId,
    endpoint::{Connection, Path, presets},
};

const ALPN: &[u8] = b"phonebridge-spike/0";

fn format_path(p: Path<'_>) -> String {
    let kind = if p.is_ip() {
        "DIRECT_IP"
    } else if p.is_relay() {
        "RELAY"
    } else {
        "OTHER"
    };
    let sel = if p.is_selected() { "*" } else { " " };
    format!(
        "[{sel}] {kind} rtt={:?} remote={:?}",
        p.rtt(),
        p.remote_addr()
    )
}

fn snapshot_paths(conn: &Connection) -> String {
    let paths = conn.paths();
    let summary: Vec<String> = paths.iter().map(format_path).collect();
    format!("paths ({}): {}", summary.len(), summary.join(" | "))
}

async fn watch_paths(label: &str, conn: Connection, duration: Duration) {
    let mut last = snapshot_paths(&conn);
    println!("{label} {last}");

    let mut tick = tokio::time::interval(Duration::from_millis(400));
    let deadline = tokio::time::sleep(duration);
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            _ = &mut deadline => break,
            _ = tick.tick() => {
                let cur = snapshot_paths(&conn);
                if cur != last {
                    println!("{label} {cur}");
                    last = cur;
                }
            }
        }
    }
}

async fn run_listen() -> Result<()> {
    let ep = Endpoint::builder(presets::N0)
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await?;

    println!("Waiting for endpoint to come online...");
    ep.online().await;
    println!("LISTEN_ENDPOINT_ID={}", ep.id());
    println!("LISTEN_ADDR={:?}", ep.addr());

    while let Some(incoming) = ep.accept().await {
        let conn = incoming.await?;
        println!("Accepted connection from {}", conn.remote_id().fmt_short());
        tokio::spawn(async move {
            let watcher = tokio::spawn(watch_paths("server", conn.clone(), Duration::from_secs(10)));
            if let Ok((mut send, mut recv)) = conn.accept_bi().await {
                if let Ok(bytes) = recv.read_to_end(1024).await {
                    let msg = String::from_utf8_lossy(&bytes);
                    println!("server received: {msg}");
                    let _ = send.write_all(b"pong").await;
                    let _ = send.finish();
                }
            }
            let _ = watcher.await;
            conn.close(0u32.into(), b"done");
        });
    }
    Ok(())
}

async fn run_dial(id_str: &str) -> Result<()> {
    let target: EndpointId = id_str.parse().context("invalid EndpointId")?;
    let ep = Endpoint::builder(presets::N0)
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await?;

    println!("Waiting for dialer endpoint to come online...");
    ep.online().await;
    println!("DIALER_ENDPOINT_ID={}", ep.id());

    let t0 = Instant::now();
    let conn = ep.connect(target, ALPN).await?;
    println!("Connected in {:?}", t0.elapsed());

    let (mut send, mut recv) = conn.open_bi().await?;
    send.write_all(b"ping").await?;
    send.finish()?;
    let reply = recv.read_to_end(1024).await?;
    println!("client received: {}", String::from_utf8_lossy(&reply));

    watch_paths("client", conn.clone(), Duration::from_secs(10)).await;
    conn.close(0u32.into(), b"done");
    ep.close().await;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("listen") => run_listen().await,
        Some("dial") => {
            let id = args.next().context("usage: iroh-spike dial <ENDPOINT_ID>")?;
            run_dial(&id).await
        }
        _ => bail!("usage: iroh-spike <listen | dial <ENDPOINT_ID>>"),
    }
}
