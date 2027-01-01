//! Optional, user-local history for verified adapter capture and preview operations.
use crate::core::identity::TerminalId;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, String>;
const HELP: &str = "daedalus access on|off|history|attaches|watch herdr|watch tmux CLIENT_TTY|badge|deny TARGET_KEY|allow TARGET_KEY\nLocal to this OS user. Covers Daedalus adapter captures and previews. Use a target key from history to block or allow that terminal generation.";
fn database() -> Result<PathBuf> {
    let registry = super::native_terminal::registry_dir()?;
    Ok(registry
        .with_file_name("pane-access")
        .join("events.sqlite3"))
}
fn open(path: &Path) -> Result<Connection> {
    let con = super::telegram_config::private_connection(path)?;
    con.execute_batch("CREATE TABLE IF NOT EXISTS settings(enabled INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS rules(target TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY,target TEXT,pane TEXT,operation TEXT,outcome TEXT,at INTEGER);
        CREATE INDEX IF NOT EXISTS recent_access ON events(target,operation,outcome,at);").map_err(|e|e.to_string())?;
    Ok(con)
}
fn existing(path: &Path) -> Result<Option<Connection>> {
    match path.try_exists() {
        Ok(false) => Ok(None),
        Ok(true) => super::telegram_config::private_connection(path).map(Some),
        Err(e) => Err(e.to_string()),
    }
}
fn enabled(con: &Connection) -> Result<bool> {
    con.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE enabled=1)",
        [],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}
#[derive(Debug, PartialEq, Eq)]
pub enum PreviewDecision {
    Allow,
    Pause,
    Deny,
}

/// A verified, audited backend capture opens the live preview. Check the
/// generation and revocation locally thereafter without reopening SQLite
/// or writing a history event for each individual terminal frame.
pub struct PreviewAccess {
    identity: String,
    audit_on_enable: bool,
    locked_since: Option<std::time::Instant>,
    path: PathBuf,
    target: String,
    connection: Option<Connection>,
}
fn target_key(id: &TerminalId) -> Result<String> {
    let hash = Sha256::digest(serde_json::to_vec(id).map_err(|e| e.to_string())?);
    Ok(format!("{hash:x}"))
}
impl PreviewAccess {
    pub fn new(id: &TerminalId) -> Result<Self> {
        id.validate().map_err(str::to_owned)?;
        Ok(Self {
            audit_on_enable: false,
            locked_since: None,
            identity: serde_json::to_string(id).map_err(|e| e.to_string())?,
            path: database()?,
            target: target_key(id)?,
            connection: None,
        })
    }
    /// Release the database handle while a Desk frame is off screen.
    /// The next check reopens the database and verifies the current policy.
    pub fn disconnect(&mut self) {
        self.connection = None;
    }
    pub fn matches(&self, key: &str) -> bool {
        self.identity == key
    }
    pub fn allowed(&mut self) -> bool {
        self.check() == PreviewDecision::Allow
    }
    pub fn check(&mut self) -> PreviewDecision {
        use PreviewDecision::*;
        use rusqlite::ErrorCode::{DatabaseBusy, DatabaseLocked};
        if self.connection.is_none() {
            match existing(&self.path) {
                Ok(None) => {
                    self.audit_on_enable = true;
                    return Allow;
                }
                Ok(Some(con)) => {
                    // A frame must never block behind N independent busy timeouts.
                    if con.busy_timeout(std::time::Duration::ZERO).is_err() {
                        return Deny;
                    }
                    self.connection = Some(con);
                }
                Err(_) => return Deny,
            }
        }
        let Some(con) = self.connection.as_mut() else {
            return Deny;
        };
        let decision = con.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE enabled=1), EXISTS(SELECT 1 FROM rules WHERE target=?1)"
        ).and_then(|mut q| q.query_row([&self.target], |row| {
            Ok((row.get::<_,bool>(0)?,row.get::<_,bool>(1)?))
        }));
        match decision {
            Err(e) if matches!(e.sqlite_error_code(), Some(DatabaseBusy | DatabaseLocked)) => {
                // Freeze the last permitted frame until access can be checked.
                // Never consume new output while a writer holds the database.
                let at = self
                    .locked_since
                    .get_or_insert_with(std::time::Instant::now);
                if at.elapsed() < std::time::Duration::from_secs(2) {
                    Pause
                } else {
                    Deny
                }
            }
            Err(_) | Ok((true, true)) => Deny,
            Ok((tracking, _)) => {
                self.locked_since = None;
                // The opening capture was audited. If history is enabled later,
                // log the already-open stream once without a new attachment.
                if tracking && self.audit_on_enable {
                    let Ok(id) = serde_json::from_str::<TerminalId>(&self.identity) else {
                        return Deny;
                    };
                    let pane = format!("{:?} {}", id.backend, &self.target[..8]);
                    if Read::record_on(con, &self.target, "preview", "read", &pane).is_err() {
                        return Deny;
                    }
                }
                self.audit_on_enable = !tracking;
                Allow
            }
        }
    }
}

pub(crate) struct Read {
    con: Connection,
    target: String,
    pane: String,
    operation: &'static str,
}
impl Read {
    pub(crate) fn begin(id: &TerminalId, preview: bool) -> Result<Option<Self>> {
        Self::at(&database()?, id, preview)
    }
    fn at(path: &Path, id: &TerminalId, preview: bool) -> Result<Option<Self>> {
        let Some(con) = existing(path)? else {
            return Ok(None);
        };
        if !enabled(&con)? {
            return Ok(None);
        }
        let target = target_key(id)?;
        let denied: bool = con
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM rules WHERE target=?)",
                [&target],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        let pane = if matches!(id.backend, crate::core::identity::Backend::Tmux) {
            format!("tmux {}", id.pane)
        } else {
            format!("{:?} {}", id.backend, &target[..8])
        };
        let read = Self {
            pane,
            con,
            target,
            operation: if preview { "preview" } else { "capture" },
        };
        if denied {
            read.record("violation")?;
            return Err("VIOLATION: a local pane access rule blocked this read".into());
        }
        Ok(Some(read))
    }
    pub(crate) fn record(mut self, outcome: &str) -> Result<()> {
        Self::record_on(
            &mut self.con,
            &self.target,
            self.operation,
            outcome,
            &self.pane,
        )
    }
    fn record_on(
        con: &mut Connection,
        target: &str,
        operation: &str,
        outcome: &str,
        pane: &str,
    ) -> Result<()> {
        let tx = con
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        // Coalesce polling previews. Store a generation fingerprint, never screen text or host paths.
        tx.execute("DELETE FROM events WHERE at<unixepoch()-604800", [])
            .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO events(target,operation,outcome,pane,at)
             SELECT ?1,?2,?3,?4,unixepoch() WHERE NOT EXISTS(SELECT 1 FROM events
             WHERE target=?1 AND operation=?2 AND outcome=?3 AND at>unixepoch()-10)",
            params![target, operation, outcome, pane],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM events WHERE seq <= (SELECT seq FROM events ORDER BY seq DESC LIMIT 1 OFFSET 2048)",[]).map_err(|e|e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }
}
pub fn run(args: &[String], out: &mut impl Write) -> Result<()> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if matches!(words.as_slice(), [] | ["--help"] | ["-h"]) {
        return writeln!(out, "{HELP}").map_err(|e| e.to_string());
    }
    #[cfg(unix)]
    if let ["watch", rest @ ..] = words.as_slice() {
        return alerts::watch(rest);
    }
    if words == ["attaches"] {
        let report =
            super::herdr_attaches::report().ok_or("Run inside a supported Herdr session")?;
        return write!(out, "{report}").map_err(|e| e.to_string());
    }
    let path = database()?;
    if words == ["on"] {
        let mut con = open(&path)?;
        let tx = con.transaction().map_err(|e| e.to_string())?;
        tx.execute_batch("DELETE FROM settings; INSERT INTO settings VALUES(1);")
            .map_err(|e| e.to_string())?;
        return tx.commit().map_err(|e| e.to_string());
    }
    if !matches!(
        words.as_slice(),
        ["off"] | ["history"] | ["badge"] | ["deny" | "allow", _]
    ) {
        return Err(HELP.into());
    }
    let Some(con) = existing(&path)? else {
        return if matches!(words.as_slice(), ["history"] | ["badge"] | ["off"]) {
            Ok(())
        } else {
            Err("Enable access history first".into())
        };
    };
    match words.as_slice() {
        ["off"] => {
            con.execute("DELETE FROM settings", [])
                .map_err(|e| e.to_string())?;
        }
        [verb @ ("allow" | "deny"), target] => {
            if target.len() != 64 || !target.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err("Use an exact target key from access history".into());
            }
            if *verb == "allow" {
                con.execute("DELETE FROM rules WHERE target=?", [target])
                    .map_err(|e| e.to_string())?;
            } else {
                let observed: bool = con
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM events WHERE target=?)",
                        [target],
                        |r| r.get(0),
                    )
                    .map_err(|e| e.to_string())?;
                if !observed {
                    return Err("No recorded terminal with this key".into());
                }
                con.execute("INSERT OR IGNORE INTO rules VALUES(?)", [target])
                    .map_err(|e| e.to_string())?;
            }
        }
        ["badge"] => {
            if let Some(text) = recent_badge(&con)? {
                writeln!(out, "{text}").map_err(|e| e.to_string())?;
            }
        }
        ["history"] => {
            let mut query = con
                .prepare(
                    "SELECT datetime(at,'unixepoch'),target,pane,operation,outcome FROM events
                WHERE at>=unixepoch()-604800 ORDER BY seq DESC LIMIT 2048",
                )
                .map_err(|e| e.to_string())?;
            let rows = query
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                let (stamp, key, pane, op, result) = row.map_err(|e| e.to_string())?;
                writeln!(out, "{stamp} UTC  Daedalus {op}  {result}  {pane}  {key}")
                    .map_err(|e| e.to_string())?;
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}
fn recent_badge(con: &Connection) -> Result<Option<String>> {
    if !enabled(con)? {
        return Ok(None);
    }
    con.query_row("SELECT operation,outcome,pane FROM events WHERE at >= unixepoch()-12 ORDER BY seq DESC LIMIT 1",[],|r|{
        let operation:String=r.get(0)?;
        let outcome:String=r.get(1)?;
        let pane:String=r.get(2)?;
        let icon=if outcome=="violation" {"VIOLATION"} else {"👁"};
        Ok(format!("{icon} Daedalus · {operation} · {pane}"))
    }).optional().map_err(|e|e.to_string())
}
pub(crate) fn badge() -> Result<Option<String>> {
    match existing(&database()?)? {
        Some(con) => recent_badge(&con),
        None => Ok(None),
    }
}

#[cfg(unix)]
mod alerts;

#[cfg(test)]
mod stream_tests {
    use super::*;
    #[test]
    fn live_preview_checks_revocation_between_polls() {
        let path =
            std::env::temp_dir().join(format!("daedalus-preview-access-{}", std::process::id()));
        let mut guard = PreviewAccess {
            identity: serde_json::to_string(&TerminalId {
                backend: crate::core::identity::Backend::Herdr,
                endpoint: "fixture".into(),
                pane: "p1".into(),
                generation: "g1".into(),
            })
            .unwrap(),
            audit_on_enable: false,
            locked_since: None,
            path: path.join("access.sqlite3"),
            target: "0123456789".into(),
            connection: None,
        };
        assert!(guard.allowed());
        let con = open(&guard.path).unwrap();
        con.execute_batch("INSERT INTO settings VALUES(1); INSERT INTO rules VALUES('other');")
            .unwrap();
        assert!(guard.allowed());
        assert_eq!(
            con.query_row("SELECT count(*) FROM events", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        con.execute_batch("BEGIN EXCLUSIVE").unwrap();
        assert_eq!(guard.check(), PreviewDecision::Pause);
        assert!(!guard.allowed());
        con.execute_batch("ROLLBACK").unwrap();
        assert!(guard.allowed());
        con.execute_batch("BEGIN EXCLUSIVE; INSERT INTO rules VALUES('0123456789')")
            .unwrap();
        assert_eq!(guard.check(), PreviewDecision::Pause);
        con.execute_batch("COMMIT").unwrap();
        assert!(!guard.allowed());
        con.execute("DELETE FROM rules WHERE target='0123456789'", [])
            .unwrap();
        assert!(guard.allowed());
        drop(guard);
        drop(con);
        std::fs::remove_dir_all(path).unwrap();
    }
}
