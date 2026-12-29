//! Install a native Herdr popup binding without replacing unrelated configuration.
use super::hook_install::{read_profile_limit, write_profile};
use std::{io::Write, path::Path};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};
const DESCRIPTION: &str = "Daedalus workspace map";
const LEGACY_COMMAND: &str = "daedalus popup";
const CONFIG_LIMIT: u64 = 1024 * 1024;
pub const HELP: &str = "daedalus herdr configure --file ABS [--key f12|prefix+LETTER] [--apply]\nPreview a Herdr popup binding available in every pane. --apply merges it into config.toml and saves a private backup. Existing conflicting bindings are refused. Run herdr config check and reload configuration after installation.\nThe popup runs daedalus popup; F12 closes it and returns to the original pane.\n";
pub fn merge(text: &str, key: &str) -> Result<String, String> {
    #[cfg(windows)]
    let popup = {
        let path = std::env::current_exe().map_err(|e| format!("Cannot locate Daedalus: {e}"))?;
        path.to_str().ok_or("Daedalus path is not valid Unicode")?;
        let native = super::hooks::windows_native_path(&path);
        windows_popup(native.to_str().ok_or("Invalid Daedalus path")?)?
    };
    #[cfg(unix)]
    let popup = LEGACY_COMMAND.to_owned();
    merge_with_command(text, key, &popup)
}

// Herdr passes this string verbatim to cmd.exe /d /c. The outer quotes are
// stripped by /c. The inner quotes protect the executable, including spaces
// and metacharacters. Environment expansion can occur even inside quotes.
#[cfg(any(windows, test))]
fn windows_popup(path: &str) -> Result<String, String> {
    if path.contains(['%', '!', '"', '\r', '\n']) {
        return Err(
            "Move Daedalus to a path without %, ! or quotes before configuring Herdr".into(),
        );
    }
    Ok(format!(r#"""{path}" popup""#))
}

fn merge_with_command(text: &str, key: &str, popup: &str) -> Result<String, String> {
    if text.len() as u64 > CONFIG_LIMIT {
        return Err("Herdr config exceeds 1 MiB".into());
    }
    if !(key
        .strip_prefix('f')
        .and_then(|v| v.parse::<u8>().ok())
        .is_some_and(|v| (1..=24).contains(&v))
        || key
            .strip_prefix("prefix+")
            .is_some_and(|s| s.len() == 1 && s.bytes().all(|c| c.is_ascii_lowercase())))
    {
        return Err("Use f1 through f24 or prefix+LETTER".into());
    }
    let mut doc = text
        .parse::<DocumentMut>()
        .map_err(|_| "Invalid Herdr TOML configuration")?;
    if doc.get("keys").is_none() {
        doc["keys"] = Item::Table(Table::new());
    }
    let keys = doc["keys"]
        .as_table_mut()
        .ok_or("Herdr keys must be a table")?;
    for (name, item) in keys.iter() {
        if name != "command" && contains_key(item, key) {
            return Err("Shortcut is already assigned in Herdr; choose another --key".into());
        }
    }
    if keys.get("command").is_none() {
        keys["command"] = Item::ArrayOfTables(ArrayOfTables::new());
    }
    let commands = keys["command"]
        .as_array_of_tables_mut()
        .ok_or("Herdr keys.command must use [[keys.command]] tables")?;
    for command in commands.iter() {
        if !managed(command, popup)
            && command
                .get("key")
                .is_some_and(|item| contains_key(item, key))
        {
            return Err(
                "Shortcut is already assigned to another command; choose another --key".into(),
            );
        }
    }
    commands.retain(|t| !managed(t, popup));
    let mut command = Table::new();
    command["key"] = value(key);
    command["command"] = value(popup);
    command["type"] = value("popup");
    command["description"] = value(DESCRIPTION);
    command["width"] = value("95%");
    command["height"] = value("95%");
    commands.push(command);
    let merged = doc.to_string();
    if merged.len() as u64 > CONFIG_LIMIT {
        return Err("Updated Herdr config would exceed 1 MiB".into());
    }
    Ok(merged)
}
fn managed(table: &Table, popup: &str) -> bool {
    table.get("description").and_then(Item::as_str) == Some(DESCRIPTION)
        && table
            .get("command")
            .and_then(Item::as_str)
            .is_some_and(|s| s == LEGACY_COMMAND || s == popup)
        && table.get("type").and_then(Item::as_str) == Some("popup")
}

fn contains_key(item: &Item, key: &str) -> bool {
    if let Some(text) = item.as_str() {
        return text.eq_ignore_ascii_case(key);
    }
    if let Some(array) = item.as_array() {
        return array
            .iter()
            .any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case(key)));
    }
    item.as_table()
        .is_some_and(|t| t.iter().any(|(_, i)| contains_key(i, key)))
}
fn read_config(path: &Path) -> Result<Vec<u8>, String> {
    read_profile_limit(path, CONFIG_LIMIT)
        .map(Option::unwrap_or_default)
        .map_err(|e| format!("Cannot read Herdr config {}: {e}", path.display()))
}

pub fn run(args: &[String], out: &mut impl Write) -> Result<(), String> {
    let configure = args.first().is_some_and(|arg| arg == "configure");
    let options = if configure { &args[1..] } else { args };
    if args.is_empty() || options == ["--help"] || options == ["-h"] {
        return out
            .write_all(HELP.as_bytes())
            .map_err(|_| "Cannot write integration help".into());
    }
    if !configure {
        return Err("Use daedalus herdr --help".into());
    }
    let (mut file, mut key, mut apply) = (None, "f12".to_owned(), false);
    let mut options = options.iter();
    while let Some(option) = options.next() {
        match option.as_str() {
            "--file" if file.is_none() => file = Some(options.next().ok_or("Missing --file")?),
            "--key" => key = options.next().ok_or("Missing --key")?.clone(),
            "--apply" if !apply => apply = true,
            _ => return Err("Invalid integration option; use --help".into()),
        }
    }
    let path = Path::new(file.ok_or("Missing --file ABS")?);
    if !path.is_absolute() {
        return Err("Herdr configuration path must be absolute".into());
    }
    let before = read_config(path)?;
    let text = std::str::from_utf8(&before).map_err(|_| "Herdr config is not UTF-8")?;
    let after = merge(text, &key)?;
    if apply && before != after.as_bytes() {
        #[cfg(windows)]
        {
            let parent = path.parent().ok_or("Missing Herdr config directory")?;
            if !parent.exists() {
                crate::platform::ensure_private_dir(parent)
                    .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
            }
            crate::platform::validate_native_profile_dir(parent).map_err(|e| {
                format!("Unsafe Herdr directory {}: {e}. Restrict access to your account, SYSTEM and Administrators.", parent.display())
            })?;
        }
        let backup = path.with_extension("toml.daedalus-backup");
        // Never overwrite a previous recovery copy.
        if !before.is_empty() && !backup.try_exists().map_err(|e| e.to_string())? {
            // Profile writes create a private temporary file even when the
            // surrounding Windows directory inherits administrative access.
            write_profile(&backup, &before)
                .map_err(|e| format!("Cannot save Herdr backup {}: {e}", backup.display()))?;
        }
        if read_config(path)? != before {
            return Err("Herdr config changed; preview again".into());
        }
        write_profile(path, after.as_bytes())
            .map_err(|e| format!("Cannot save Herdr config {}: {e}", path.display()))?;
    }
    writeln!(
        out,
        "{}: {key} opens Daedalus as a Herdr popup in every pane. F12 closes the popup.{}",
        if apply { "Configured" } else { "Preview" },
        if apply {
            " Run herdr config check and reload configuration."
        } else {
            " Add --apply to install."
        }
    )
    .map_err(|_| "Cannot write integration result".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merge_preserves_comments_and_commands_is_idempotent_and_refuses_collisions() {
        let original = "# user's config\n[theme]\nname = 'dark'\n[[keys.command]]\nkey = 'prefix+y'\ncommand = 'lazygit'\n";
        let once = merge(original, "f12").unwrap();
        assert!(once.contains("# user's config"));
        assert!(once.contains("lazygit"));
        let twice = merge(&once, "f12").unwrap();
        assert_eq!(once, twice);
        assert!(merge("[keys]\nzoom = 'f12'", "f12").is_err());
        assert!(merge("[[keys.command]]\nkey = 'f12'\ncommand = 'other'", "f12").is_err());
        assert!(merge("[broken", "f12").is_err());
    }

    #[test]
    fn configure_help_matches_parent_and_does_not_require_a_file() {
        for flag in ["--help", "-h"] {
            for args in [vec![flag.into()], vec!["configure".into(), flag.into()]] {
                let mut out = Vec::new();
                run(&args, &mut out).unwrap();
                assert_eq!(out, HELP.as_bytes());
            }
        }
        assert!(run(&["configure".into(), "--unknown".into()], &mut Vec::new()).is_err());
    }

    #[test]
    fn windows_popup_upgrades_only_the_managed_binding() {
        let popup = windows_popup(r"C:\Users\A & B\Daedalus\daedalus.exe").unwrap();
        assert_eq!(popup, r#"""C:\Users\A & B\Daedalus\daedalus.exe" popup""#);
        let old = merge_with_command("", "f12", LEGACY_COMMAND).unwrap();
        let upgraded = merge_with_command(&old, "f12", &popup).unwrap();
        let doc = upgraded.parse::<DocumentMut>().unwrap();
        let commands = doc["keys"]["command"].as_array_of_tables().unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(
            commands.get(0).unwrap()["command"].as_str(),
            Some(popup.as_str())
        );
        assert_eq!(
            merge_with_command(&upgraded, "f12", &popup).unwrap(),
            upgraded
        );
        let edited = old.replace(LEGACY_COMMAND, "custom popup");
        assert!(merge_with_command(&edited, "f12", &popup).is_err());
        assert!(windows_popup(r"C:\%USER%\daedalus.exe").is_err());
        assert!(windows_popup(r"C:\!USER!\daedalus.exe").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn herdr_cmd_tail_preserves_the_path_and_popup_argument() {
        use std::{fs, os::windows::process::CommandExt, process::Command};
        let dir = std::env::temp_dir().join(format!("herdr A & B {}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let stub = dir.join("daedalus.cmd");
        fs::write(&stub, "@echo %*\r\n").unwrap();
        let output = Command::new("cmd.exe")
            .args(["/d", "/c"])
            .raw_arg(windows_popup(stub.to_str().unwrap()).unwrap())
            .output()
            .unwrap();
        fs::remove_dir_all(dir).unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "popup");
    }
}
