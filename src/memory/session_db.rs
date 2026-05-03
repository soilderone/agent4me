use std::path::PathBuf;

use rusqlite::{params, Connection, Result as SqlResult};
use serde::{Deserialize, Serialize};
use tracing::{debug, info};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub platform: String,
    pub title: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: i64,
    pub session_id: String,
    pub role: String,
    pub content: String,
    pub timestamp: i64,
}

pub struct SessionDb {
    conn: Connection,
}

impl SessionDb {
    pub fn open(path: &str) -> SqlResult<Self> {
        let conn = if path == ":memory:" {
            Connection::open_in_memory()?
        } else {
            let p = PathBuf::from(path);
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            Connection::open(path)?
        };

        let mut db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&mut self) -> SqlResult<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                platform TEXT NOT NULL DEFAULT 'cli',
                title TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                FOREIGN KEY (session_id) REFERENCES sessions(id)
            );

            CREATE INDEX IF NOT EXISTS idx_messages_session ON messages(session_id);
            CREATE INDEX IF NOT EXISTS idx_messages_timestamp ON messages(timestamp);

            CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                content,
                content='messages',
                content_rowid='id'
            );

            CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
                INSERT INTO messages_fts(rowid, content) VALUES (new.id, new.content);
            END;

            CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, content) VALUES('delete', old.id, old.content);
            END;

            CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, content) VALUES('delete', old.id, old.content);
                INSERT INTO messages_fts(rowid, content) VALUES (new.id, new.content);
            END;"
        )?;
        debug!("SessionDb migrated");
        Ok(())
    }

    pub fn create_session(&self, id: &str, platform: &str, title: &str) -> SqlResult<()> {
        let now = now_secs();
        self.conn.execute(
            "INSERT OR IGNORE INTO sessions (id, platform, title, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)",
            params![id, platform, title, now],
        )?;
        debug!("Created session: {} ({})", id, platform);
        Ok(())
    }

    pub fn save_message(&self, session_id: &str, role: &str, content: &str) -> SqlResult<i64> {
        let now = now_secs();
        self.conn.execute(
            "INSERT INTO messages (session_id, role, content, timestamp) VALUES (?1, ?2, ?3, ?4)",
            params![session_id, role, content, now],
        )?;

        let id = self.conn.last_insert_rowid();

        self.conn.execute(
            "UPDATE sessions SET updated_at = ?1 WHERE id = ?2",
            params![now, session_id],
        )?;

        if role == "user" {
            let title: String = content.chars().take(50).collect();
            self.conn.execute(
                "UPDATE sessions SET title = ?1 WHERE id = ?2 AND title = ''",
                params![title, session_id],
            )?;
        }

        Ok(id)
    }

    pub fn get_session(&self, id: &str) -> SqlResult<Option<Session>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, platform, title, created_at, updated_at FROM sessions WHERE id = ?1",
        )?;

        let session = stmt
            .query_row(params![id], |row| {
                Ok(Session {
                    id: row.get(0)?,
                    platform: row.get(1)?,
                    title: row.get(2)?,
                    created_at: row.get(3)?,
                    updated_at: row.get(4)?,
                })
            })
            .ok();

        Ok(session)
    }

    pub fn get_messages(&self, session_id: &str, limit: usize) -> SqlResult<Vec<Message>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, session_id, role, content, timestamp FROM messages WHERE session_id = ?1 ORDER BY timestamp ASC LIMIT ?2",
        )?;

        let messages = stmt
            .query_map(params![session_id, limit as i64], |row| {
                Ok(Message {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    role: row.get(2)?,
                    content: row.get(3)?,
                    timestamp: row.get(4)?,
                })
            })?
            .filter_map(|m| m.ok())
            .collect();

        Ok(messages)
    }

    pub fn get_recent_messages(&self, session_id: &str, count: usize) -> SqlResult<Vec<Message>> {
        let total: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE session_id = ?1",
                params![session_id],
                |row| row.get(0),
            )
            .unwrap_or(0);

        let offset = (total as usize).saturating_sub(count);

        let mut stmt = self.conn.prepare(
            "SELECT id, session_id, role, content, timestamp FROM messages WHERE session_id = ?1 ORDER BY timestamp ASC LIMIT ?2 OFFSET ?3",
        )?;

        let messages = stmt
            .query_map(params![session_id, count as i64, offset as i64], |row| {
                Ok(Message {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    role: row.get(2)?,
                    content: row.get(3)?,
                    timestamp: row.get(4)?,
                })
            })?
            .filter_map(|m| m.ok())
            .collect();

        Ok(messages)
    }

    pub fn search_messages(&self, query: &str, limit: usize) -> SqlResult<Vec<Message>> {
        let mut stmt = self.conn.prepare(
            "SELECT m.id, m.session_id, m.role, m.content, m.timestamp
             FROM messages m
             JOIN messages_fts fts ON m.id = fts.rowid
             WHERE messages_fts MATCH ?1
             ORDER BY rank
             LIMIT ?2",
        )?;

        let fts_query = query
            .split_whitespace()
            .filter(|w| w.len() >= 2)
            .map(|w| format!("\"{}\"", w))
            .collect::<Vec<_>>()
            .join(" OR ");

        if fts_query.is_empty() {
            return Ok(Vec::new());
        }

        let messages = stmt
            .query_map(params![fts_query, limit as i64], |row| {
                Ok(Message {
                    id: row.get(0)?,
                    session_id: row.get(1)?,
                    role: row.get(2)?,
                    content: row.get(3)?,
                    timestamp: row.get(4)?,
                })
            })?
            .filter_map(|m| m.ok())
            .collect();

        Ok(messages)
    }

    pub fn list_sessions(&self, limit: usize) -> SqlResult<Vec<Session>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, platform, title, created_at, updated_at FROM sessions ORDER BY updated_at DESC LIMIT ?1",
        )?;

        let sessions = stmt
            .query_map(params![limit as i64], |row| {
                Ok(Session {
                    id: row.get(0)?,
                    platform: row.get(1)?,
                    title: row.get(2)?,
                    created_at: row.get(3)?,
                    updated_at: row.get(4)?,
                })
            })?
            .filter_map(|s| s.ok())
            .collect();

        Ok(sessions)
    }

    pub fn delete_session(&self, id: &str) -> SqlResult<usize> {
        self.conn
            .execute("DELETE FROM messages WHERE session_id = ?1", params![id])?;
        let count = self
            .conn
            .execute("DELETE FROM sessions WHERE id = ?1", params![id])?;
        info!("Deleted session: {} ({} rows)", id, count);
        Ok(count)
    }

    pub fn message_count(&self, session_id: &str) -> SqlResult<i64> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE session_id = ?1",
                params![session_id],
                |row| row.get(0),
            )
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_and_get_session() {
        let db = SessionDb::open(":memory:").unwrap();
        db.create_session("s1", "cli", "").unwrap();
        let session = db.get_session("s1").unwrap().unwrap();
        assert_eq!(session.id, "s1");
        assert_eq!(session.platform, "cli");
    }

    #[test]
    fn save_and_get_messages() {
        let db = SessionDb::open(":memory:").unwrap();
        db.create_session("s1", "cli", "").unwrap();
        db.save_message("s1", "user", "hello").unwrap();
        db.save_message("s1", "assistant", "hi there").unwrap();

        let msgs = db.get_messages("s1", 10).unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, "user");
        assert_eq!(msgs[1].role, "assistant");
    }

    #[test]
    fn auto_title_from_user_message() {
        let db = SessionDb::open(":memory:").unwrap();
        db.create_session("s1", "cli", "").unwrap();
        db.save_message("s1", "user", "What is the weather today?").unwrap();

        let session = db.get_session("s1").unwrap().unwrap();
        assert_eq!(session.title, "What is the weather today?");
    }

    #[test]
    fn fts_search() {
        let db = SessionDb::open(":memory:").unwrap();
        db.create_session("s1", "cli", "").unwrap();
        db.save_message("s1", "user", "Rust is a systems programming language").unwrap();
        db.save_message("s1", "assistant", "Yes, Rust provides memory safety").unwrap();
        db.create_session("s2", "cli", "").unwrap();
        db.save_message("s2", "user", "Python is great for data science").unwrap();

        let results = db.search_messages("Rust programming", 10).unwrap();
        assert!(!results.is_empty());
        assert!(results[0].content.contains("Rust"));
    }

    #[test]
    fn get_recent_messages() {
        let db = SessionDb::open(":memory:").unwrap();
        db.create_session("s1", "cli", "").unwrap();
        for i in 0..10 {
            db.save_message("s1", "user", &format!("message {}", i)).unwrap();
        }

        let recent = db.get_recent_messages("s1", 3).unwrap();
        assert_eq!(recent.len(), 3);
    }

    #[test]
    fn delete_session_cascade() {
        let db = SessionDb::open(":memory:").unwrap();
        db.create_session("s1", "cli", "").unwrap();
        db.save_message("s1", "user", "hello").unwrap();

        db.delete_session("s1").unwrap();
        assert!(db.get_session("s1").unwrap().is_none());
        assert!(db.get_messages("s1", 10).unwrap().is_empty());
    }

    #[test]
    fn list_sessions_ordered() {
        let db = SessionDb::open(":memory:").unwrap();
        db.create_session("s1", "cli", "first").unwrap();
        db.create_session("s2", "cli", "second").unwrap();
        db.save_message("s2", "user", "msg").unwrap();

        let sessions = db.list_sessions(10).unwrap();
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].id, "s2");
    }

    #[test]
    fn message_count() {
        let db = SessionDb::open(":memory:").unwrap();
        db.create_session("s1", "cli", "").unwrap();
        db.save_message("s1", "user", "a").unwrap();
        db.save_message("s1", "user", "b").unwrap();

        assert_eq!(db.message_count("s1").unwrap(), 2);
    }
}
