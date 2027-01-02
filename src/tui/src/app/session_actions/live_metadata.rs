//! Only process-bound evidence. Never search for the newest session in a profile.
use super::*;

fn owned(path: &Path) -> Option<fs::Metadata> {
    let m = fs::symlink_metadata(path).ok()?;
    (m.is_file()
        && m.uid() == unsafe { libc::geteuid() }
        && m.nlink() == 1
        && m.mode() & 0o022 == 0)
        .then_some(m)
}

pub(super) fn default_model(
    process: &ProcessEvidence,
    guard: &mut MetadataGuard<'_>,
) -> Option<String> {
    let profile = Path::new(&process.profile);
    if !profile.is_absolute() {
        return None;
    }
    let path = profile.join("config.toml").canonicalize().ok()?;
    if owned(&path)?.len() > 65536 {
        return None;
    }
    let bytes = guard.read(&path).ok()??;
    let doc = std::str::from_utf8(&bytes)
        .ok()?
        .parse::<toml_edit::DocumentMut>()
        .ok()?;
    let name = doc.get("model")?.as_str()?;
    (!name.is_empty()
        && name.len() <= 80
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:".contains(&b)))
    .then(|| name.into())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeSession {
    pid: u32,
    proc_start: String,
    session_id: String,
    cwd: String,
}

fn claude(process: &ProcessEvidence, guard: &mut MetadataGuard<'_>) -> Result<Option<String>> {
    let path = Path::new(&process.profile)
        .join("sessions")
        .join(format!("{}.json", process.pid));
    if !path.exists() {
        return Ok(None);
    }
    if owned(&path).is_none_or(|m| m.mode() & 0o077 != 0) {
        return Err("Untrusted Claude registration".into());
    }
    let bytes = guard
        .read(&path)?
        .ok_or("Claude registration disappeared")?;
    guard.json(&bytes)?;
    let row: ClaudeSession =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid Claude registration")?;
    if row.pid.to_string() != process.pid
        || row.proc_start != process.start
        || row.cwd != process.cwd
        || !checkpoints::canonical_uuid(&row.session_id)
    {
        return Err("Stale Claude registration".into());
    }
    Ok(Some(row.session_id))
}

/// The status line supplies a model, never a conversation ID for routing.
pub(super) fn status_model(p: &ProcessEvidence, guard: &mut MetadataGuard<'_>) -> Option<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Observation {
        pid: u32,
        proc_start: String,
        session_id: String,
        model: String,
    }
    let path = Path::new(&p.profile)
        .join("daedalus-models")
        .join(format!("{}.json", p.pid));
    if !path.is_absolute() {
        return None;
    }
    let m = owned(&path)?;
    if m.mode() & 0o077 != 0 || m.len() > 1024 {
        return None;
    }
    let bytes = guard.read(&path).ok()??;
    guard.json(&bytes).ok()?;
    let row: Observation = serde_json::from_slice(&bytes).ok()?;
    (row.pid.to_string() == p.pid
        && row.proc_start == p.start
        && row.model.len() <= 80
        && row.model.as_bytes().first()?.is_ascii_alphanumeric()
        && row
            .model
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-:".contains(&c))
        && claude(p, guard).ok()?? == row.session_id)
        .then_some(row.model)
}

fn rollout_id<'a>(root: &Path, path: &'a Path) -> Option<&'a str> {
    let file = path
        .file_name()?
        .to_str()?
        .strip_prefix("rollout-")?
        .strip_suffix(".jsonl")?;
    let stamp = file.get(..20)?;
    if !stamp
        .bytes()
        .zip(b"0000-00-00T00-00-00-")
        .all(|(c, expected)| {
            if *expected == b'0' {
                c.is_ascii_digit()
            } else {
                c == *expected
            }
        })
    {
        return None;
    }
    let id = file.get(20..)?;
    let date = root
        .join(&stamp[..4])
        .join(&stamp[5..7])
        .join(&stamp[8..10]);
    (path.parent()? == date && checkpoints::canonical_uuid(id)).then_some(id)
}

fn codex(
    proc_dir: &Path,
    process: &ProcessEvidence,
    guard: &mut MetadataGuard<'_>,
) -> Result<Option<String>> {
    let Ok(root) = Path::new(&process.profile).join("sessions").canonicalize() else {
        return Ok(None);
    };
    let Ok(fds) = fs::read_dir(proc_dir.join("fd")) else {
        return Ok(None);
    };
    let mut found = None;
    for fd in fds {
        guard.entries(1)?;
        let fd = fd.map_err(|_| "Cannot inspect Codex descriptors")?;
        let Ok(path) = fs::read_link(fd.path()) else {
            continue;
        };
        let Some(id) = rollout_id(&root, &path) else {
            continue;
        };
        guard.byte_work(path.as_os_str().len())?;
        let info = guard.process_file(&proc_dir.join("fdinfo").join(fd.file_name()))?;
        let flags = std::str::from_utf8(&info)
            .ok()
            .and_then(|s| s.lines().find_map(|line| line.strip_prefix("flags:")))
            .and_then(|s| i32::from_str_radix(s.trim(), 8).ok())
            .ok_or("Missing Codex descriptor flags")?;
        if flags & libc::O_ACCMODE == libc::O_RDONLY {
            continue;
        }
        let open = fs::metadata(fd.path()).map_err(|_| "Codex descriptor disappeared")?;
        let file = owned(&path).ok_or("Untrusted Codex rollout")?;
        if (open.dev(), open.ino()) != (file.dev(), file.ino())
            || fs::read_link(fd.path()).ok().as_ref() != Some(&path)
        {
            return Err("Codex descriptor changed".into());
        }
        if found
            .replace(id.to_owned())
            .is_some_and(|other| other != id)
        {
            return Err("Multiple active Codex rollouts".into());
        }
    }
    Ok(found)
}

pub(super) fn resolve(
    adapter: &Terminals,
    process: &ProcessEvidence,
    harness: &str,
    launch: Option<String>,
    guard: &mut MetadataGuard<'_>,
) -> Result<Option<String>> {
    if !Path::new(&process.profile).is_absolute() {
        return Ok(launch);
    }
    let reported = match harness {
        "claude" => claude(process, guard)?,
        "codex" => codex(&adapter.proc_root.join(&process.pid), process, guard)?,
        _ => None,
    };
    let Some(sid) = reported else {
        return Ok(launch);
    };
    let args =
        harnesses::conversation_argv(&process.argv, harness).ok_or("No interactive launch")?;
    checkpoints::resolve_sid(args, harness, &sid)
}
