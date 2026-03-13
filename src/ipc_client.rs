//! Single-shot IPC client for CLI commands.

use anyhow::{Context, Result};
use serde_json::json;
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

/// Send a single IPC command to the gateway and get response.
pub async fn send_ipc(
    sock_path: &Path,
    cmd: &str,
    args: serde_json::Value,
) -> Result<serde_json::Value> {
    let stream = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        UnixStream::connect(sock_path),
    )
    .await
    .context("connection timeout")?
    .context("failed to connect to gateway")?;

    let (read_half, mut write_half) = stream.into_split();
    let req = format!("{}\n", json!({"cmd": cmd, "args": args}));
    write_half.write_all(req.as_bytes()).await?;

    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(35),
        reader.read_line(&mut line),
    )
    .await
    .context("response timeout")?
    .context("read error")?;

    let resp: serde_json::Value = serde_json::from_str(&line)?;
    Ok(resp)
}

/// Synchronous wrapper: send IPC in a new tokio runtime.
pub fn send_ipc_sync(sock_path: &Path, cmd: &str, args: serde_json::Value) -> Result<serde_json::Value> {
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(send_ipc(sock_path, cmd, args))
}

/// Open a streaming IPC connection for group events.
pub async fn ipc_subscribe(
    sock_path: &Path,
    group: &str,
) -> Result<(
    BufReader<tokio::net::unix::OwnedReadHalf>,
    tokio::net::unix::OwnedWriteHalf,
)> {
    let stream = UnixStream::connect(sock_path).await?;
    let (read_half, mut write_half) = stream.into_split();

    let req = format!(
        "{}\n",
        json!({"cmd": "group_subscribe", "args": {"group": group}})
    );
    write_half.write_all(req.as_bytes()).await?;

    let mut reader = BufReader::new(read_half);
    // Read initial ack
    let mut ack = String::new();
    reader.read_line(&mut ack).await?;

    Ok((reader, write_half))
}
