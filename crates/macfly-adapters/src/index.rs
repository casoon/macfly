//! Lokaler Volltextindex (SQLite FTS5) für Notizen und Mails.
//!
//! Der Index wird aus den Adaptern befüllt, also mit denselben Scope-Regeln und
//! DLP-Schwärzungen wie `notes read` / `mail read`. Gespeichert wird nur der
//! geschwärzte Text; die Datei ist nur für den Nutzer lesbar (`0600`).
//! Private Apple-Datenbanken werden nie angefasst.

use std::path::Path;

use macfly_core::config::ProfileConfig;
use macfly_core::error::MacflyError;
use rusqlite::{Connection, params};
use serde::Serialize;

use crate::mail::{ListMailQuery, MailAdapter};
use crate::notes::{ListNotesQuery, NotesAdapter};

pub struct SearchIndex {
    conn: Connection,
}

#[derive(Debug, Serialize)]
pub struct IndexHit {
    pub id: String,
    pub source: String,
    pub title: String,
    pub container: String,
    pub date: Option<String>,
    pub snippet: String,
}

#[derive(Debug, Serialize)]
pub struct IndexStatus {
    pub path: String,
    pub size_bytes: u64,
    pub notes: usize,
    pub mail: usize,
    pub last_updated: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct UpdateReport {
    pub source: String,
    pub added: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub skipped: usize,
}

fn db_err(e: rusqlite::Error) -> MacflyError {
    MacflyError::ScriptError(format!("Suchindex: {e}"))
}

/// Macht aus Nutzereingabe eine sichere FTS5-Abfrage: jedes Wort wird zu einem
/// Präfix-Term, alle Terme müssen vorkommen.
fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split_whitespace()
        .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

impl SearchIndex {
    pub fn open(path: &Path) -> Result<Self, MacflyError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path).map_err(db_err)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS docs (
                rowid INTEGER PRIMARY KEY,
                id TEXT NOT NULL UNIQUE,
                source TEXT NOT NULL,
                title TEXT NOT NULL,
                container TEXT NOT NULL,
                date TEXT,
                stamp TEXT NOT NULL,
                indexed_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(
                title, body, tokenize = 'unicode61 remove_diacritics 2'
            );",
        )
        .map_err(db_err)?;
        Ok(Self { conn })
    }

    fn is_current(&self, id: &str, stamp: &str) -> Result<bool, MacflyError> {
        let found: Option<String> = self
            .conn
            .query_row("SELECT stamp FROM docs WHERE id = ?1", [id], |r| r.get(0))
            .ok();
        Ok(found.as_deref() == Some(stamp))
    }

    #[allow(clippy::too_many_arguments)]
    fn upsert(
        &mut self,
        id: &str,
        source: &str,
        title: &str,
        container: &str,
        date: Option<&str>,
        stamp: &str,
        body: &str,
    ) -> Result<(), MacflyError> {
        let tx = self.conn.transaction().map_err(db_err)?;
        let old: Option<i64> = tx
            .query_row("SELECT rowid FROM docs WHERE id = ?1", [id], |r| r.get(0))
            .ok();
        if let Some(rowid) = old {
            tx.execute("DELETE FROM fts WHERE rowid = ?1", [rowid])
                .map_err(db_err)?;
            tx.execute("DELETE FROM docs WHERE rowid = ?1", [rowid])
                .map_err(db_err)?;
        }
        tx.execute(
            "INSERT INTO docs (id, source, title, container, date, stamp) VALUES (?1,?2,?3,?4,?5,?6)",
            params![id, source, title, container, date, stamp],
        )
        .map_err(db_err)?;
        let rowid = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO fts (rowid, title, body) VALUES (?1, ?2, ?3)",
            params![rowid, title, body],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)
    }

    fn remove_missing(&mut self, source: &str, keep: &[String]) -> Result<usize, MacflyError> {
        let existing: Vec<(i64, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT rowid, id FROM docs WHERE source = ?1")
                .map_err(db_err)?;
            stmt.query_map([source], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(db_err)?
                .filter_map(Result::ok)
                .collect()
        };
        let keep: std::collections::HashSet<&str> = keep.iter().map(String::as_str).collect();
        let mut removed = 0;
        for (rowid, id) in existing {
            if !keep.contains(id.as_str()) {
                self.conn
                    .execute("DELETE FROM fts WHERE rowid = ?1", [rowid])
                    .map_err(db_err)?;
                self.conn
                    .execute("DELETE FROM docs WHERE rowid = ?1", [rowid])
                    .map_err(db_err)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Indiziert alle erlaubten Notizen; geänderte werden neu gelesen, gelöschte entfernt.
    pub fn update_notes(
        &mut self,
        adapter: &NotesAdapter,
        profile_name: &str,
        profile: &ProfileConfig,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<UpdateReport, MacflyError> {
        let list = adapter.list(profile_name, profile, &ListNotesQuery::default())?;
        let total = list.notes.len();
        let mut report = UpdateReport {
            source: "notes".to_string(),
            ..Default::default()
        };
        let mut keep = Vec::with_capacity(total);
        for (i, n) in list.notes.iter().enumerate() {
            progress(i + 1, total);
            let key = format!("notes:{}", n.id);
            keep.push(key.clone());
            let stamp = n.modified_at.clone().unwrap_or_default();
            if self.is_current(&key, &stamp)? {
                report.unchanged += 1;
                continue;
            }
            match adapter.read(profile_name, profile, &n.id, false, false) {
                Ok(d) => {
                    self.upsert(
                        &key,
                        "notes",
                        &d.title,
                        &d.folder_path,
                        d.modified_at.as_deref(),
                        &stamp,
                        &d.body_text,
                    )?;
                    report.added += 1;
                }
                Err(MacflyError::ScopeDenied(_) | MacflyError::NotFound(_)) => report.skipped += 1,
                Err(e) => return Err(e),
            }
        }
        report.removed = self.remove_missing("notes", &keep)?;
        Ok(report)
    }

    /// Indiziert die letzten `limit` Mails eines Postfachs. Bereits bekannte bleiben unverändert;
    /// nicht mehr gelistete Mails werden nicht entfernt, weil die Liste nur ein Ausschnitt ist.
    pub fn update_mail(
        &mut self,
        adapter: &MailAdapter,
        profile_name: &str,
        profile: &ProfileConfig,
        query: &ListMailQuery,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<UpdateReport, MacflyError> {
        let list = adapter.list(profile_name, profile, query)?;
        let total = list.messages.len();
        let mut report = UpdateReport {
            source: "mail".to_string(),
            ..Default::default()
        };
        for (i, m) in list.messages.iter().enumerate() {
            progress(i + 1, total);
            let key = format!("mail:{}:{}:{}", m.account, m.mailbox, m.local_id);
            let stamp = m.date_received.clone().unwrap_or_default();
            if self.is_current(&key, &stamp)? {
                report.unchanged += 1;
                continue;
            }
            match adapter.read(
                profile_name,
                profile,
                &m.local_id,
                Some(&m.account),
                Some(&m.mailbox),
                false,
            ) {
                Ok(d) => {
                    let title = format!("{} — {}", d.subject, d.sender);
                    self.upsert(
                        &key,
                        "mail",
                        &title,
                        &format!("{}/{}", d.account, d.mailbox),
                        d.date_received.as_deref(),
                        &stamp,
                        &d.body_text,
                    )?;
                    report.added += 1;
                }
                Err(MacflyError::ScopeDenied(_) | MacflyError::NotFound(_)) => report.skipped += 1,
                Err(e) => return Err(e),
            }
        }
        Ok(report)
    }

    pub fn search(
        &self,
        query: &str,
        source: Option<&str>,
        limit: usize,
    ) -> Result<Vec<IndexHit>, MacflyError> {
        let Some(q) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let mut stmt = self
            .conn
            .prepare(
                "SELECT d.id, d.source, d.title, d.container, d.date,
                        snippet(fts, 1, '[', ']', ' … ', 12)
                 FROM fts JOIN docs d ON d.rowid = fts.rowid
                 WHERE fts MATCH ?1 AND (?2 IS NULL OR d.source = ?2)
                 ORDER BY bm25(fts, 5.0, 1.0)
                 LIMIT ?3",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![q, source, limit as i64], |r| {
                Ok(IndexHit {
                    id: r.get(0)?,
                    source: r.get(1)?,
                    title: r.get(2)?,
                    container: r.get(3)?,
                    date: r.get(4)?,
                    snippet: r.get::<_, String>(5)?.replace('\n', " "),
                })
            })
            .map_err(db_err)?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn status(&self, path: &Path) -> Result<IndexStatus, MacflyError> {
        let count = |source: &str| -> usize {
            self.conn
                .query_row(
                    "SELECT COUNT(*) FROM docs WHERE source = ?1",
                    [source],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap_or(0) as usize
        };
        let last_updated = self
            .conn
            .query_row("SELECT MAX(indexed_at) FROM docs", [], |r| r.get(0))
            .ok()
            .flatten();
        Ok(IndexStatus {
            path: path.display().to_string(),
            size_bytes: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
            notes: count("notes"),
            mail: count("mail"),
            last_updated,
        })
    }

    pub fn clear(&mut self) -> Result<(), MacflyError> {
        self.conn
            .execute_batch("DELETE FROM fts; DELETE FROM docs;")
            .map_err(db_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_index(tag: &str) -> (SearchIndex, std::path::PathBuf) {
        let path =
            std::env::temp_dir().join(format!("macfly-index-{tag}-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        (SearchIndex::open(&path).unwrap(), path)
    }

    #[test]
    fn search_finds_prefix_and_ignores_special_characters() {
        let (mut idx, path) = temp_index("search");
        idx.upsert(
            "notes:1",
            "notes",
            "Steuer 2025",
            "Privat",
            None,
            "a",
            "Belege für die Steuererklärung",
        )
        .unwrap();
        idx.upsert(
            "mail:1",
            "mail",
            "Rechnung",
            "Work/INBOX",
            None,
            "b",
            "Bitte überweisen",
        )
        .unwrap();
        assert_eq!(idx.search("steuerer", None, 10).unwrap().len(), 1);
        assert_eq!(
            idx.search("ueberweisen OR \"(", Some("mail"), 10)
                .unwrap()
                .len(),
            0
        );
        assert_eq!(idx.search("Rechnung", Some("notes"), 10).unwrap().len(), 0);
        assert_eq!(idx.search("   ", None, 10).unwrap().len(), 0);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn upsert_replaces_and_unchanged_is_detected() {
        let (mut idx, path) = temp_index("upsert");
        idx.upsert("notes:1", "notes", "A", "F", None, "v1", "alpha")
            .unwrap();
        assert!(idx.is_current("notes:1", "v1").unwrap());
        idx.upsert("notes:1", "notes", "A", "F", None, "v2", "beta")
            .unwrap();
        assert!(!idx.is_current("notes:1", "v1").unwrap());
        assert_eq!(idx.search("alpha", None, 10).unwrap().len(), 0);
        assert_eq!(idx.search("beta", None, 10).unwrap().len(), 1);
        assert_eq!(idx.remove_missing("notes", &[]).unwrap(), 1);
        assert_eq!(idx.search("beta", None, 10).unwrap().len(), 0);
        let _ = std::fs::remove_file(path);
    }
}
