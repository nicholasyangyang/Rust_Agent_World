//! Nostr SDK wrapper for NIP-17 encrypted direct messages.

use anyhow::{Context, Result};
use nostr_sdk::prelude::*;
use regex::Regex;
use std::collections::HashSet;
use std::sync::{Arc, LazyLock};
use tokio::sync::Mutex;
use tracing::{debug, info, warn};

/// Compiled regex for ciphertext detection (I4: compile once, not per-call).
static CIPHERTEXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9+/]{64,}={0,2}$").unwrap());

/// Load keys from key.json, or generate and save new ones.
pub fn load_or_create_keys(key_path: &str) -> Result<Keys> {
    let path = crate::config::expand_tilde(key_path);
    if path.exists() {
        let content = std::fs::read_to_string(&path)?;
        let data: serde_json::Value = serde_json::from_str(&content)?;
        let nsec = data["nsec"]
            .as_str()
            .context("missing nsec in key file")?;
        let secret_key = SecretKey::parse(nsec)?;
        let keys = Keys::new(secret_key);
        info!("Loaded keys from {:?}", path);
        return Ok(keys);
    }

    let keys = Keys::generate();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let content = serde_json::json!({
        "nsec": keys.secret_key().to_bech32()?,
        "npub": keys.public_key().to_bech32()?,
    });
    let content_str = serde_json::to_string_pretty(&content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true).mode(0o600);
        std::io::Write::write_all(&mut opts.open(&path)?, content_str.as_bytes())?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&path, &content_str)?;
    }
    info!("Generated new keys, saved to {:?}", path);
    Ok(keys)
}

/// Return first 12 chars of npub + ".."
pub fn npub_short(npub: &str) -> String {
    let end = npub.len().min(12);
    format!("{}..", &npub[..end])
}

/// Detect base64-encoded ciphertext that wasn't properly decrypted.
fn looks_like_ciphertext(text: &str) -> bool {
    if text.len() < 64 {
        return false;
    }
    if text.contains('\n') || text.contains(' ') {
        return false;
    }
    CIPHERTEXT_RE.is_match(text)
}

/// Connect to Nostr relays and return the Client.
/// The Client is thread-safe (internally Arc-based) — no external Mutex needed.
pub async fn connect_nostr(
    keys: &Keys,
    relays: &[String],
    proxy: &str,
) -> Result<(Client, Vec<String>)> {
    let mut opts = Options::default();

    if !proxy.is_empty() {
        let (host, port) = if proxy.contains(':') {
            let parts: Vec<&str> = proxy.rsplitn(2, ':').collect();
            let port: u16 = parts[0].parse().unwrap_or(1080);
            let host = parts[1].to_string();
            (host, port)
        } else {
            (proxy.to_string(), 1080)
        };
        let addr = std::net::SocketAddr::new(host.parse()?, port);
        opts = opts.connection(Connection::new().proxy(addr));
    }

    let client = ClientBuilder::default()
        .signer(keys.clone())
        .opts(opts)
        .build();

    for relay_url in relays {
        match client.add_relay(relay_url.as_str()).await {
            Ok(_) => debug!("Added relay: {}", relay_url),
            Err(e) => warn!("Failed to add relay {}: {}", relay_url, e),
        }
    }

    client.connect().await;

    let relay_map = client.relays().await;
    let connected: Vec<String> = relay_map.keys().map(|url| url.to_string()).collect();
    info!("Connected to {} relay(s)", connected.len());

    Ok((client, connected))
}

/// Send a NIP-17 encrypted DM via the nostr-sdk Client (thread-safe, no mutex needed).
pub async fn send_dm(client: &Client, recipient_npub: &str, text: &str) -> Result<()> {
    let recipient = PublicKey::parse(recipient_npub)?;
    let empty_tags: Vec<Tag> = vec![];
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        client.send_private_msg(recipient, text, empty_tags),
    )
    .await
    .context("send_dm timeout")??;
    let end = text.len().min(50);
    debug!("Sent DM to {}: {}", npub_short(recipient_npub), &text[..end]);
    Ok(())
}

/// Subscribe to NIP-17 gift wraps and call the callback for each DM.
/// This blocks — run in a spawned task.
pub async fn subscribe_and_handle<F, Fut>(
    client: &Client,
    keys: &Keys,
    on_dm: F,
) -> Result<()>
where
    F: Fn(String, String) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{

    let since = Timestamp::from_secs(
        Timestamp::now().as_u64().saturating_sub(7 * 86400),
    );
    let filter = Filter::new()
        .pubkey(keys.public_key())
        .kind(Kind::GiftWrap)
        .since(since)
        .limit(0);
    client.subscribe(vec![filter], None).await?;
    info!("Subscribed to NIP-17 DMs");

    let signer_keys = keys.clone();
    let own_pubkey = keys.public_key();
    let seen_ids: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));

    client
        .handle_notifications(|notification| {
            let on_dm_ref = &on_dm;
            let seen_ids = seen_ids.clone();
            let signer_keys = signer_keys.clone();

            async move {
                if let RelayPoolNotification::Event { event, .. } = notification {
                    if event.kind == Kind::GiftWrap {
                        let event_id = event.id.to_hex();
                        let mut seen = seen_ids.lock().await;
                        if seen.contains(&event_id) {
                            return Ok(false);
                        }
                        seen.insert(event_id);
                        if seen.len() > 10000 {
                            seen.clear();
                        }
                        drop(seen);

                        let p_keys: Vec<PublicKey> = event
                            .tags
                            .iter()
                            .filter_map(|t: &Tag| {
                                if let Some(TagStandard::PublicKey {
                                    public_key, ..
                                }) = t.as_standardized()
                                {
                                    Some(*public_key)
                                } else {
                                    None
                                }
                            })
                            .collect();
                        if !p_keys.is_empty() && !p_keys.contains(&own_pubkey) {
                            debug!("Skipped gift wrap: p tag not for us");
                            return Ok(false);
                        }

                        match UnwrappedGift::from_gift_wrap(&signer_keys, &event).await {
                            Ok(unwrapped) => {
                                let sender_npub =
                                    unwrapped.sender.to_bech32().unwrap_or_default();
                                let content = unwrapped.rumor.content.clone();

                                if looks_like_ciphertext(&content) {
                                    debug!(
                                        "Skipped garbled content from {}",
                                        npub_short(&sender_npub)
                                    );
                                    return Ok(false);
                                }

                                let end = content.len().min(50);
                                debug!(
                                    "Received DM from {}: {}",
                                    npub_short(&sender_npub),
                                    &content[..end]
                                );
                                on_dm_ref(sender_npub, content).await;
                            }
                            Err(e) => {
                                debug!("Ignored gift wrap: {}", e);
                            }
                        }
                    }
                }
                Ok(false) // keep listening
            }
        })
        .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_npub_short() {
        assert_eq!(npub_short("npub1abcdefghijk"), "npub1abcdefg..");
        assert_eq!(npub_short("short"), "short..");
    }

    #[test]
    fn test_looks_like_ciphertext() {
        assert!(!looks_like_ciphertext("abc"));
        assert!(!looks_like_ciphertext(
            "hello world this is a very long string that is longer than 64 chars"
        ));
        let b64 =
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/ABCD";
        assert!(looks_like_ciphertext(b64));
        assert!(!looks_like_ciphertext(
            "This is a normal message that happens to be quite long"
        ));
    }

    #[test]
    fn test_load_or_create_keys_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let key_path = dir.path().join("key.json");
        let key_str = key_path.to_str().unwrap();

        let keys1 = load_or_create_keys(key_str).unwrap();
        let npub1 = keys1.public_key().to_bech32().unwrap();

        let keys2 = load_or_create_keys(key_str).unwrap();
        let npub2 = keys2.public_key().to_bech32().unwrap();

        assert_eq!(npub1, npub2);
    }
}
