//! Read-only client metadata. Never copy raw server log lines to the UI or journal.
#[cfg(unix)]
pub(super) fn report() -> Option<String> {
    use std::{env, path::PathBuf};
    let session = env::var("HERDR_SESSION").ok()?;
    let home = PathBuf::from(env::var_os("HOME")?);
    if session.is_empty()
        || session.len() > 80
        || session == "."
        || session == ".."
        || !session
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Some("Herdr attach log unavailable: invalid session name.\n".into());
    }
    let root = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let dir = root.join("herdr/sessions").join(&session);
    if !dir.is_absolute()
        || env::var_os("HERDR_SOCKET_PATH").is_some_and(|s| s != dir.join("herdr.sock"))
    {
        return Some("Herdr attach log unavailable: nonstandard session path.\n".into());
    }
    let mut out = format!(
        "Herdr attach log · {session} · UTC · newest first\nClient IDs are server-local, not identities or proof of pane reads.\n"
    );
    match read(&dir.join("herdr-server.log")) {
        Ok(rows) => out.push_str(&rows),
        Err(_) => out.push_str("Unavailable: cannot safely read this server log.\n"),
    }
    Some(out)
}
#[cfg(not(unix))]
pub(super) fn report() -> Option<String> {
    None
}

#[cfg(unix)]
fn read(path: &std::path::Path) -> std::io::Result<String> {
    use std::{
        fs::OpenOptions,
        io::{Read, Seek, SeekFrom},
        os::unix::fs::{MetadataExt, OpenOptionsExt},
    };
    crate::core::layouts::check_path(path).map_err(std::io::Error::other)?;
    let mut f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = f.metadata()?;
    if !meta.is_file() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    const LIMIT: u64 = 8 * 1024 * 1024;
    let offset = meta.len().saturating_sub(LIMIT);
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::new();
    f.take(meta.len() - offset).read_to_end(&mut buf)?;
    Ok(parse(&buf, offset > 0))
}
#[cfg(unix)]
fn parse(buf: &[u8], clipped: bool) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let mut lines = buf.split(|&b| b == b'\n');
    if clipped {
        lines.next();
    }
    lines.next_back(); // Ignore incomplete writes.
    let mut count = 0;
    for raw in lines.rev() {
        if raw.len() > 2048 || !raw.is_ascii() {
            continue;
        }
        let Ok(line) = std::str::from_utf8(raw) else {
            continue;
        };
        let mut words = line.split_ascii_whitespace();
        let Some(ts) = words.next() else { continue };
        if ts.len() < 20
            || ts.len() > 30
            || !ts.ends_with('Z')
            || !ts[..19].bytes().zip(b"0000-00-00T00:00:00").all(|(c, &p)| {
                if p == b'0' {
                    c.is_ascii_digit()
                } else {
                    c == p
                }
            })
            || (ts.len() > 20
                && (ts.len() < 22
                    || ts.as_bytes()[19] != b'.'
                    || !ts[20..ts.len() - 1].bytes().all(|b| b.is_ascii_digit())))
            || words.next() != Some("INFO")
            || words.next() != Some("herdr::server::headless:")
        {
            continue;
        }
        let scope = match words.next() {
            Some("client") => "session",
            Some("terminal") => match (words.next(), words.next()) {
                (Some("observe"), Some("client")) => "observe",
                (Some("attach"), Some("client")) => "terminal",
                _ => continue,
            },
            _ => continue,
        };
        let action = match words.next() {
            Some("connected") => "ATTACH",
            Some("detached" | "disconnected") => "DETACH",
            _ => continue,
        };
        let Some(id) = words
            .next()
            .and_then(|v| v.strip_prefix("client_id="))
            .and_then(|v| v.parse::<u64>().ok())
        else {
            continue;
        };
        if count == 64 {
            out.push_str("Showing latest 64 events.\n");
            break;
        }
        let terminal = words
            .filter_map(|v| v.strip_prefix("terminal_id=term_"))
            .find(|v| !v.is_empty() && v.len() <= 48 && v.bytes().all(|c| c.is_ascii_hexdigit()))
            .map(|t| format!(" term_{t}"))
            .unwrap_or_default();
        let _ = writeln!(out, "{ts}  {action}  client #{id}  {scope}{terminal}");
        count += 1;
    }
    if count == 0 {
        out.push_str("No recognized connection events in available log.\n")
    }
    if clipped {
        out.push_str("Partial history: last 8 MiB only.\n")
    }
    out
}
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn pairs_and_redacts() {
        let text = "2026-12-15T09:28:37.971845Z  INFO herdr::server::headless: client connected client_id=22 cols=146 secret\n";
        let result = parse(
            format!(
                "{text}{}{}",
                text.replace("connected", "detached"),
                text.trim()
            )
            .as_bytes(),
            false,
        );
        assert!(
            result
                .lines()
                .next()
                .unwrap()
                .contains("DETACH  client #22")
        );
        assert!(result.contains("ATTACH  client #22"));
        assert_eq!(result.lines().count(), 2);
        assert!(!result.contains("secret"));
        let direct = text
            .replace("client connected", "terminal observe client connected")
            .replace("secret", "terminal_id=term_abc123");
        assert!(parse(direct.as_bytes(), false).contains("observe term_abc123"));
        assert!(
            !parse(
                text.replace("client connected", "direct terminal client connected")
                    .as_bytes(),
                false
            )
            .contains("ATTACH")
        );
        assert!(!parse(text.as_bytes(), true).contains("ATTACH"));
        assert_eq!(
            parse(text.repeat(80).as_bytes(), false)
                .matches("ATTACH")
                .count(),
            64
        );
        assert!(!parse(text.replace("22 ", "22x ").as_bytes(), false).contains("ATTACH"));
        assert!(!parse(format!("unrelated {text}").as_bytes(), false).contains("ATTACH"));
    }
}
