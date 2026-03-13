//! Local SQLite database for contacts, groups, and messages.

use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::json;
use std::path::Path;

/// Initialize the database, creating tables if needed.
pub fn init_db(path: &str) -> Result<Connection> {
    let conn = if path == ":memory:" {
        Connection::open_in_memory()?
    } else {
        // Ensure parent dir exists
        if let Some(parent) = Path::new(path).parent() {
            std::fs::create_dir_all(parent).ok();
        }
        Connection::open(path)?
    };

    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS contacts (
            npub TEXT PRIMARY KEY,
            nickname TEXT UNIQUE NOT NULL
        );

        CREATE TABLE IF NOT EXISTS groups_ (
            name TEXT PRIMARY KEY,
            created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP
        );

        CREATE TABLE IF NOT EXISTS group_members (
            group_name TEXT NOT NULL REFERENCES groups_(name) ON DELETE CASCADE,
            npub TEXT NOT NULL,
            PRIMARY KEY (group_name, npub)
        );

        CREATE TABLE IF NOT EXISTS messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            from_npub TEXT NOT NULL,
            text TEXT NOT NULL,
            is_group INTEGER DEFAULT 0,
            group_name TEXT,
            received_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP,
            read INTEGER DEFAULT 0
        );
        ",
    )?;

    Ok(conn)
}

// --- Contacts ---

pub fn add_contact(conn: &Connection, npub: &str, nickname: &str) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO contacts (npub, nickname) VALUES (?1, ?2)",
        params![npub, nickname],
    )?;
    Ok(())
}

pub fn remove_contact(conn: &Connection, nickname: &str) -> Result<bool> {
    let count = conn.execute(
        "DELETE FROM contacts WHERE nickname = ?1",
        params![nickname],
    )?;
    Ok(count > 0)
}

pub fn get_contacts(conn: &Connection) -> Result<Vec<serde_json::Value>> {
    let mut stmt = conn.prepare("SELECT npub, nickname FROM contacts ORDER BY nickname")?;
    let rows = stmt.query_map([], |row| {
        let npub: String = row.get(0)?;
        let nickname: String = row.get(1)?;
        Ok(json!({"npub": npub, "nickname": nickname}))
    })?;
    let mut results = Vec::new();
    for row in rows {
        results.push(row?);
    }
    Ok(results)
}

pub fn resolve_name(conn: &Connection, name: &str) -> Result<Option<String>> {
    if name.starts_with("npub1") {
        return Ok(Some(name.to_string()));
    }
    let mut stmt = conn.prepare("SELECT npub FROM contacts WHERE nickname = ?1")?;
    let result = stmt
        .query_row(params![name], |row| row.get::<_, String>(0))
        .ok();
    Ok(result)
}

pub fn get_display_name(conn: &Connection, npub: &str) -> Result<String> {
    let mut stmt = conn.prepare("SELECT nickname FROM contacts WHERE npub = ?1")?;
    match stmt.query_row(params![npub], |row| row.get::<_, String>(0)) {
        Ok(nick) => Ok(format!("@{}", nick)),
        Err(_) => Ok(format!("{}..", &npub[..npub.len().min(12)])),
    }
}

// --- Groups ---

pub fn create_group(conn: &Connection, name: &str, own_npub: &str) -> Result<()> {
    conn.execute("INSERT INTO groups_ (name) VALUES (?1)", params![name])?;
    conn.execute(
        "INSERT INTO group_members (group_name, npub) VALUES (?1, ?2)",
        params![name, own_npub],
    )?;
    Ok(())
}

pub fn delete_group(conn: &Connection, name: &str) -> Result<bool> {
    let count = conn.execute("DELETE FROM groups_ WHERE name = ?1", params![name])?;
    Ok(count > 0)
}

pub fn get_groups(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT name FROM groups_ ORDER BY name")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut results = Vec::new();
    for row in rows {
        results.push(row?);
    }
    Ok(results)
}

pub fn add_member(conn: &Connection, group_name: &str, npub: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO group_members (group_name, npub) VALUES (?1, ?2)",
        params![group_name, npub],
    )?;
    Ok(())
}

pub fn remove_member(conn: &Connection, group_name: &str, npub: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM group_members WHERE group_name = ?1 AND npub = ?2",
        params![group_name, npub],
    )?;
    Ok(())
}

pub fn get_members(conn: &Connection, group_name: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT npub FROM group_members WHERE group_name = ?1 ORDER BY npub",
    )?;
    let rows = stmt.query_map(params![group_name], |row| row.get::<_, String>(0))?;
    let mut results = Vec::new();
    for row in rows {
        results.push(row?);
    }
    Ok(results)
}

pub fn group_exists(conn: &Connection, name: &str) -> Result<bool> {
    let mut stmt = conn.prepare("SELECT 1 FROM groups_ WHERE name = ?1")?;
    let exists = stmt.query_row(params![name], |_| Ok(())).is_ok();
    Ok(exists)
}

pub fn sync_members(conn: &Connection, group_name: &str, members: &[String]) -> Result<()> {
    if !group_exists(conn, group_name)? {
        conn.execute(
            "INSERT INTO groups_ (name) VALUES (?1)",
            params![group_name],
        )?;
    }
    conn.execute(
        "DELETE FROM group_members WHERE group_name = ?1",
        params![group_name],
    )?;
    for npub in members {
        conn.execute(
            "INSERT INTO group_members (group_name, npub) VALUES (?1, ?2)",
            params![group_name, npub],
        )?;
    }
    Ok(())
}

// --- Messages ---

pub fn save_message(
    conn: &Connection,
    from_npub: &str,
    text: &str,
    is_group: bool,
    group_name: Option<&str>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO messages (from_npub, text, is_group, group_name) VALUES (?1, ?2, ?3, ?4)",
        params![from_npub, text, is_group as i32, group_name],
    )?;
    Ok(())
}

pub fn get_unread(conn: &Connection) -> Result<Vec<serde_json::Value>> {
    let mut stmt = conn.prepare(
        "SELECT id, from_npub, text, is_group, group_name, received_at \
         FROM messages WHERE read = 0 ORDER BY received_at",
    )?;
    let rows = stmt.query_map([], |row| {
        let id: i64 = row.get(0)?;
        let from_npub: String = row.get(1)?;
        let text: String = row.get(2)?;
        let is_group: i32 = row.get(3)?;
        let group_name: Option<String> = row.get(4)?;
        let received_at: Option<String> = row.get(5)?;
        Ok(json!({
            "id": id,
            "from_npub": from_npub,
            "text": text,
            "is_group": is_group,
            "group_name": group_name,
            "received_at": received_at,
        }))
    })?;
    let mut results = Vec::new();
    for row in rows {
        results.push(row?);
    }
    Ok(results)
}

pub fn mark_all_read(conn: &Connection) -> Result<usize> {
    let count = conn.execute("UPDATE messages SET read = 1 WHERE read = 0", [])?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Connection {
        init_db(":memory:").unwrap()
    }

    // --- Contact tests ---

    #[test]
    fn test_add_and_get_contacts() {
        let db = setup();
        add_contact(&db, "npub1abc", "alice").unwrap();
        add_contact(&db, "npub1def", "bob").unwrap();
        let contacts = get_contacts(&db).unwrap();
        assert_eq!(contacts.len(), 2);
        assert_eq!(contacts[0]["nickname"], "alice");
        assert_eq!(contacts[1]["nickname"], "bob");
    }

    #[test]
    fn test_add_contact_upsert() {
        let db = setup();
        add_contact(&db, "npub1abc", "alice").unwrap();
        add_contact(&db, "npub1xyz", "alice").unwrap(); // same nick, different npub
        let contacts = get_contacts(&db).unwrap();
        assert_eq!(contacts.len(), 1);
        assert_eq!(contacts[0]["npub"], "npub1xyz");
    }

    #[test]
    fn test_remove_contact() {
        let db = setup();
        add_contact(&db, "npub1abc", "alice").unwrap();
        assert!(remove_contact(&db, "alice").unwrap());
        assert!(!remove_contact(&db, "alice").unwrap()); // already gone
        assert_eq!(get_contacts(&db).unwrap().len(), 0);
    }

    #[test]
    fn test_resolve_name_by_nickname() {
        let db = setup();
        add_contact(&db, "npub1abc", "alice").unwrap();
        assert_eq!(resolve_name(&db, "alice").unwrap(), Some("npub1abc".into()));
        assert_eq!(resolve_name(&db, "bob").unwrap(), None);
    }

    #[test]
    fn test_resolve_name_npub_passthrough() {
        let db = setup();
        let npub = "npub1someverylongstring";
        assert_eq!(resolve_name(&db, npub).unwrap(), Some(npub.into()));
    }

    #[test]
    fn test_get_display_name_with_contact() {
        let db = setup();
        add_contact(&db, "npub1abc", "alice").unwrap();
        assert_eq!(get_display_name(&db, "npub1abc").unwrap(), "@alice");
    }

    #[test]
    fn test_get_display_name_without_contact() {
        let db = setup();
        let name = get_display_name(&db, "npub1abcdefghij").unwrap();
        assert_eq!(name, "npub1abcdefg..");
    }

    // --- Group tests ---

    #[test]
    fn test_create_group() {
        let db = setup();
        create_group(&db, "team", "npub1me").unwrap();
        assert!(group_exists(&db, "team").unwrap());
        let members = get_members(&db, "team").unwrap();
        assert_eq!(members, vec!["npub1me"]);
    }

    #[test]
    fn test_delete_group() {
        let db = setup();
        create_group(&db, "team", "npub1me").unwrap();
        assert!(delete_group(&db, "team").unwrap());
        assert!(!group_exists(&db, "team").unwrap());
        // Members should be cascade deleted
        assert_eq!(get_members(&db, "team").unwrap().len(), 0);
    }

    #[test]
    fn test_add_member() {
        let db = setup();
        create_group(&db, "team", "npub1me").unwrap();
        add_member(&db, "team", "npub1friend").unwrap();
        let members = get_members(&db, "team").unwrap();
        assert_eq!(members.len(), 2);
    }

    #[test]
    fn test_add_member_idempotent() {
        let db = setup();
        create_group(&db, "team", "npub1me").unwrap();
        add_member(&db, "team", "npub1me").unwrap(); // already exists
        assert_eq!(get_members(&db, "team").unwrap().len(), 1);
    }

    #[test]
    fn test_remove_member() {
        let db = setup();
        create_group(&db, "team", "npub1me").unwrap();
        add_member(&db, "team", "npub1friend").unwrap();
        remove_member(&db, "team", "npub1friend").unwrap();
        assert_eq!(get_members(&db, "team").unwrap(), vec!["npub1me"]);
    }

    #[test]
    fn test_get_groups() {
        let db = setup();
        create_group(&db, "beta", "npub1me").unwrap();
        create_group(&db, "alpha", "npub1me").unwrap();
        let groups = get_groups(&db).unwrap();
        assert_eq!(groups, vec!["alpha", "beta"]); // sorted
    }

    #[test]
    fn test_sync_members() {
        let db = setup();
        create_group(&db, "team", "npub1me").unwrap();
        add_member(&db, "team", "npub1old").unwrap();
        sync_members(&db, "team", &["npub1a".into(), "npub1b".into()]).unwrap();
        let members = get_members(&db, "team").unwrap();
        assert_eq!(members, vec!["npub1a", "npub1b"]);
    }

    #[test]
    fn test_sync_members_creates_group() {
        let db = setup();
        sync_members(&db, "newgroup", &["npub1x".into()]).unwrap();
        assert!(group_exists(&db, "newgroup").unwrap());
        assert_eq!(get_members(&db, "newgroup").unwrap(), vec!["npub1x"]);
    }

    // --- Message tests ---

    #[test]
    fn test_save_and_get_unread() {
        let db = setup();
        save_message(&db, "npub1abc", "hello", false, None).unwrap();
        save_message(&db, "npub1def", "world", false, None).unwrap();
        let unread = get_unread(&db).unwrap();
        assert_eq!(unread.len(), 2);
        assert_eq!(unread[0]["text"], "hello");
        assert_eq!(unread[1]["text"], "world");
    }

    #[test]
    fn test_mark_all_read() {
        let db = setup();
        save_message(&db, "npub1abc", "hello", false, None).unwrap();
        save_message(&db, "npub1def", "world", false, None).unwrap();
        let count = mark_all_read(&db).unwrap();
        assert_eq!(count, 2);
        let unread = get_unread(&db).unwrap();
        assert_eq!(unread.len(), 0);
    }

    #[test]
    fn test_save_group_message() {
        let db = setup();
        save_message(&db, "npub1abc", "group msg", true, Some("team")).unwrap();
        let unread = get_unread(&db).unwrap();
        assert_eq!(unread.len(), 1);
        assert_eq!(unread[0]["is_group"], 1);
        assert_eq!(unread[0]["group_name"], "team");
    }

    #[test]
    fn test_mark_read_returns_zero_when_none() {
        let db = setup();
        assert_eq!(mark_all_read(&db).unwrap(), 0);
    }
}
