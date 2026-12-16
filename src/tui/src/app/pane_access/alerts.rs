use super::{Result, database, enabled, existing};
use crate::adapters::process;
use std::{process::Command, time::Duration};

fn run(program: &str, args: &[&str]) -> Result<Vec<u8>> {
    let output = process::run(
        Command::new(program).args(args),
        Duration::from_secs(4),
        65536,
    )
    .map_err(|_| format!("{program} unavailable"))?;
    if !output.status.success() {
        return Err(format!("{program} request failed"));
    }
    Ok(output.stdout)
}
fn violations() -> Result<Vec<String>> {
    let Some(db) = existing(&database()?)? else {
        return Ok(vec![]);
    };
    if !enabled(&db)? {
        return Err("Access history off".into());
    }
    let mut stmt=db.prepare("SELECT seq,datetime(at,'unixepoch'),operation,substr(pane,1,80) FROM events WHERE outcome='violation' ORDER BY seq DESC LIMIT 64").map_err(|_|"Access query unavailable")?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(|_| "Access query failed")?;
    let mut result = vec![];
    for row in rows {
        let (seq, stamp, op, pane) = row.map_err(|_| "Invalid access event")?;
        if matches!(op.as_str(), "capture" | "preview")
            && pane
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"%:_ .-".contains(&c))
        {
            result.push(format!("event {seq} {stamp} UTC blocked {op} {pane}"));
        }
    }
    Ok(result)
}
enum Target {
    Herdr(String),
    Tmux(String),
}
impl Target {
    fn clients(&self) -> Result<Vec<String>> {
        match self {
            Self::Herdr(_) => {
                let report =
                    super::super::herdr_attaches::report().ok_or("Missing Herdr session")?;
                if !report.starts_with("Herdr attach log") || report.contains("Unavailable:") {
                    return Err("Herdr server log unavailable".into());
                }
                Ok(report
                    .lines()
                    .filter(|s| s.contains("  client #"))
                    .map(String::from)
                    .collect())
            }
            Self::Tmux(_) => {
                let bytes = run(
                    "tmux",
                    &[
                        "list-clients",
                        "-F",
                        "#{client_pid} #{client_created} #{session_id}",
                    ],
                )?;
                let mut ids = Vec::new();
                for line in std::str::from_utf8(&bytes)
                    .map_err(|_| "Invalid tmux reply")?
                    .lines()
                {
                    let fields: Vec<_> = line.split_ascii_whitespace().collect();
                    let [pid, created, session] = fields.as_slice() else {
                        return Err("Invalid client".into());
                    };
                    if pid.parse::<u32>().is_err()
                        || created.parse::<u64>().is_err()
                        || session
                            .strip_prefix('$')
                            .and_then(|s| s.parse::<u64>().ok())
                            .is_none()
                    {
                        return Err("Invalid tmux identity".into());
                    }
                    ids.push(format!("PID {pid} since {created} session {session}"));
                }
                Ok(ids)
            }
        }
    }
    fn show(&self, title: &str, body: &str) -> Result<()> {
        match self {
            Self::Herdr(session) => {
                let bytes = run(
                    "herdr",
                    &[
                        "--session",
                        session,
                        "notification",
                        "show",
                        title,
                        "--body",
                        body,
                        "--position",
                        "bottom-left",
                        "--sound",
                        "none",
                    ],
                )?;
                let value: serde_json::Value = serde_json::from_slice(&bytes)
                    .map_err(|_| "Invalid Herdr notification receipt")?;
                if value["result"]["shown"] != true {
                    return Err("Herdr did not display notice".into());
                }
            }
            Self::Tmux(tty) => {
                run(
                    "tmux",
                    &[
                        "display-message",
                        "-c",
                        tty,
                        "-l",
                        &format!("{title}: {body}"),
                    ],
                )?;
            }
        }
        Ok(())
    }
}
fn changes(old: &[String], new: &[String], tmux: bool) -> Vec<String> {
    let mut events = vec![];
    for v in new.iter().filter(|v| !old.contains(v)) {
        events.push(if tmux {
            format!("ATTACH {v}")
        } else {
            v.clone()
        });
    }
    if tmux {
        for v in old.iter().filter(|v| !new.contains(v)) {
            events.push(format!("DETACH {v}"));
        }
    }
    events
}
pub(super) fn watch(args: &[&str]) -> Result<()> {
    let target = match args {
        ["herdr"] => {
            let s = std::env::var("HERDR_SESSION").map_err(|_| "Set HERDR_SESSION")?;
            if s.starts_with('-')
                || s.is_empty()
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                return Err("Invalid session".into());
            }
            Target::Herdr(s)
        }
        ["tmux", tty]
            if tty.starts_with("/dev/")
                && !tty.contains("..")
                && tty
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b)) =>
        {
            Target::Tmux((*tty).into())
        }
        _ => return Err(super::HELP.into()),
    };
    let mut prior: [Option<Vec<String>>; 2] = [None, None];
    let mut failed = [false; 2];
    loop {
        for (i, (title, result)) in [
            ("ATTACH LOG", target.clients()),
            ("VIOLATION", violations()),
        ]
        .into_iter()
        .enumerate()
        {
            let now = match result {
                Ok(v) => v,
                Err(e) => {
                    if !failed[i] {
                        eprintln!("{title}: {e}");
                        failed[i] = true;
                    }
                    continue;
                }
            };
            if failed[i] {
                eprintln!("{title} restored");
                failed[i] = false;
            }
            if let Some(old) = prior[i].replace(now) {
                let delta = changes(
                    &old,
                    prior[i].as_deref().unwrap_or_default(),
                    i == 0 && matches!(target, Target::Tmux(_)),
                );
                if let Some(first) = delta.first() {
                    let body = if delta.len() == 1 {
                        first.clone()
                    } else {
                        format!("{first} (+{} more)", delta.len() - 1)
                    };
                    if let Err(e) = target.show(title, &body) {
                        eprintln!("{title}: {e}")
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2))
    }
}
#[test]
fn distinguishes_history_rolloff_from_detach() {
    let old = ["a".to_string(), "b".to_string()];
    let new = ["c".to_string(), "b".to_string()];
    assert_eq!(changes(&old, &new, false), ["c"]);
    assert_eq!(changes(&old, &new, true), ["ATTACH c", "DETACH a"]);
    assert!(changes(&new, &new, true).is_empty());
}
