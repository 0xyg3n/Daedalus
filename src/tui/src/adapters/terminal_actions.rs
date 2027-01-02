//! Exact-target terminal operations. Receipts describe submission, not execution
//! completion; transport failure after mutation is never safe to retry blindly.
use super::terminals::{Terminals, identity};
use crate::core::{checkpoints::LaunchPlan, identity::Backend};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

type Result<T> = std::result::Result<T, String>;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptState {
    Accepted,
    Submitted,
    Unconfirmed,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    pub state: ReceiptState,
    pub message: String,
    pub terminal: Option<Value>,
}
impl Receipt {
    fn accepted(message: &str) -> Self {
        Self {
            state: ReceiptState::Accepted,
            message: message.into(),
            terminal: None,
        }
    }
    fn submitted() -> Self {
        Self {
            state: ReceiptState::Submitted,
            message: "Input submitted; completion is not confirmed".into(),
            terminal: None,
        }
    }
    fn uncertain(message: &str) -> Self {
        Self {
            state: ReceiptState::Unconfirmed,
            message: message.into(),
            terminal: None,
        }
    }
}
#[derive(Debug, Clone)]
pub enum Action {
    Send(String),
    Keys(Vec<String>),
    Interrupt,
    Close,
    Focus,
    Rename(String),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    Split,
    Right,
    Window,
}
fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Terminal lacks required {key}"))
}
fn validate_text(text: &str) -> Result<()> {
    if text.trim().is_empty() || text.len() > 64_000 || text.contains('\0') {
        return Err("Supply nonempty text within 64000 bytes, without NUL".into());
    }
    Ok(())
}
fn validate_keys(keys: &[String]) -> Result<()> {
    if keys.is_empty()
        || keys.len() > 64
        || keys.iter().any(|k| {
            k.is_empty()
                || k.len() > 40
                || k.starts_with('-')
                || !k
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-+_".contains(&b))
        })
    {
        return Err("Invalid key sequence".into());
    }
    Ok(())
}
fn validate_environment(environment: &std::collections::BTreeMap<String, String>) -> Result<()> {
    let home = environment
        .get("HOME")
        .ok_or("Launch requires an explicit HOME")?;
    let path = environment
        .get("PATH")
        .ok_or("Launch requires an explicit PATH")?;
    if !Path::new(home).is_absolute()
        || !Path::new(home).is_dir()
        || path.is_empty()
        || std::env::split_paths(path).any(|p| !p.is_absolute())
    {
        return Err(
            "Launch requires an existing absolute HOME and an absolute PATH search list".into(),
        );
    }
    if environment.len() > 128
        || environment.iter().any(|(key, value)| {
            key.is_empty()
                || key.len() > 128
                || !key
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || value.contains('\0')
                || value.len() > 64_000
        })
    {
        return Err("Invalid launch environment".into());
    }
    Ok(())
}
impl Terminals {
    pub fn capture(&self, saved: &Value, lines: usize) -> Result<String> {
        self.capture_formatted(saved, lines, false, false)
    }
    /// Preserve terminal colors only for the VT preview renderer. Plain-text
    /// exports and checkpoint excerpts continue to use capture().
    pub fn preview(&self, saved: &Value, lines: usize) -> Result<String> {
        self.capture_formatted(saved, lines, true, false)
    }
    /// Read the actual viewport. Limiting recent output to the height of
    /// a smaller tile can return only the blank rows below the prompt.
    pub fn viewport(&self, saved: &Value) -> Result<String> {
        self.capture_formatted(saved, 200, true, true)
    }
    fn capture_formatted(
        &self,
        saved: &Value,
        lines: usize,
        ansi: bool,
        visible: bool,
    ) -> Result<String> {
        let actual = self.verify(saved)?;
        let id = identity(&actual)?;
        let read = crate::app::pane_access::Read::begin(&id, ansi)?;
        let lines = lines.clamp(1, 500).to_string();
        let start = format!("-{lines}");
        let (binary, mut args) = match id.backend {
            Backend::Native => {
                let capture = crate::app::native_terminal::capture(&id.endpoint, &id.generation)?;
                if let Some(read) = read {
                    read.record("read")?;
                }
                // Full native VT frames carry absolute cursor movement. The
                // line-oriented fallback uses the same capture's text grid.
                return Ok(if ansi && !visible {
                    capture.ansi
                } else {
                    capture.text
                });
            }
            Backend::Tmux => (
                &self.tmux,
                vec![
                    "-S",
                    &id.endpoint,
                    "capture-pane",
                    "-p",
                    "-t",
                    &id.pane,
                    "-S",
                    &start,
                ],
            ),
            Backend::Herdr => (
                &self.herdr,
                vec![
                    "--session",
                    &id.endpoint,
                    "pane",
                    "read",
                    &id.pane,
                    "--source",
                    if visible {
                        "visible"
                    } else {
                        "recent-unwrapped"
                    },
                    "--lines",
                    &lines,
                ],
            ),
        };
        if visible {
            // Both commands above end with a history range. Omit it for a viewport.
            args.truncate(args.len() - 2);
        }
        if ansi {
            args.push(if id.backend == Backend::Tmux {
                "-e"
            } else {
                "--ansi"
            });
        }
        let text = self.query(binary, &args)?;
        self.verify(saved)?;
        if let Some(read) = read {
            read.record("read")?;
        }
        Ok(text)
    }
    pub fn action(&self, saved: &Value, action: Action) -> Result<Receipt> {
        match &action {
            Action::Send(s) | Action::Rename(s) => validate_text(s)?,
            Action::Keys(k) => validate_keys(k)?,
            _ => (),
        }
        let actual = self.verify(saved)?;
        let id = identity(&actual)?;
        if id.backend == Backend::Native {
            use crate::app::native_terminal as native;
            let result = match action {
                Action::Send(text) => {
                    native::input(&id.endpoint, &id.generation, format!("{text}\r").as_bytes())
                }
                Action::Keys(keys) => {
                    native::input(&id.endpoint, &id.generation, &super::native::keys(&keys)?)
                }
                Action::Interrupt => native::input(&id.endpoint, &id.generation, &[3]),
                Action::Close => native::close(&id.endpoint, &id.generation),
                Action::Rename(name) => native::rename(
                    &id.endpoint,
                    &id.generation,
                    &name,
                    field(&actual, "workspace_id")?,
                ),
                Action::Focus => {
                    return Ok(Receipt::accepted(
                        "Select Attach or Watch to open this native terminal",
                    ));
                }
            };
            return ack(result);
        }
        if id.backend == Backend::Tmux {
            let run = |args: &[&str]| {
                let mut argv = vec!["-S", id.endpoint.as_str()];
                argv.extend_from_slice(args);
                self.query(&self.tmux, &argv)
            };
            match action {
                Action::Send(text) => {
                    if run(&["send-keys", "-t", &id.pane, "-l", "--", &text]).is_err() {
                        return Ok(Receipt::uncertain(
                            "Input transfer is unconfirmed; inspect the terminal before retrying",
                        ));
                    }
                    if self.verify(saved).is_err() {
                        return Ok(Receipt::uncertain(
                            "Terminal changed after input transfer; Enter was not sent",
                        ));
                    }
                    if run(&["send-keys", "-t", &id.pane, "Enter"]).is_err() {
                        return Ok(Receipt::uncertain(
                            "Enter submission is unconfirmed; inspect the terminal before retrying",
                        ));
                    }
                    Ok(Receipt::submitted())
                }
                Action::Keys(keys) => {
                    let mut args = vec!["send-keys", "-t", &id.pane];
                    args.extend(keys.iter().map(String::as_str));
                    ack(run(&args))
                }
                Action::Interrupt => ack(run(&["send-keys", "-t", &id.pane, "C-c"])),
                Action::Close => ack(run(&["kill-pane", "-t", &id.pane])),
                Action::Rename(text) => ack(run(&["select-pane", "-t", &id.pane, "-T", &text])),
                Action::Focus => {
                    let target = format!(
                        "{}:{}",
                        field(&actual, "session_id")?,
                        field(&actual, "window_id")?
                    );
                    if run(&["select-window", "-t", &target]).is_err()
                        || self.verify(saved).is_err()
                    {
                        return Ok(Receipt::uncertain(
                            "Window focus is unconfirmed; pane focus was not submitted",
                        ));
                    }
                    ack(run(&["select-pane", "-t", &id.pane]))
                }
            }
        } else {
            let run = |args: &[&str]| self.herdr_result(&id.endpoint, args);
            match action {
                Action::Send(text) => {
                    if actual
                        .get("agent")
                        .is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                    {
                        if run(&["agent", "prompt", &id.pane, &text]).is_err() {
                            return Ok(Receipt::uncertain(
                                "Prompt submission is unconfirmed; inspect the terminal before retrying",
                            ));
                        }
                    } else {
                        if run(&["pane", "send-text", &id.pane, &text]).is_err() {
                            return Ok(Receipt::uncertain(
                                "Input transfer is unconfirmed; inspect the terminal before retrying",
                            ));
                        }
                        if self.verify(saved).is_err() {
                            return Ok(Receipt::uncertain(
                                "Terminal changed after input transfer; Enter was not sent",
                            ));
                        }
                        if run(&["pane", "send-keys", &id.pane, "enter"]).is_err() {
                            return Ok(Receipt::uncertain(
                                "Enter submission is unconfirmed; inspect the terminal before retrying",
                            ));
                        }
                    }
                    Ok(Receipt::submitted())
                }
                Action::Keys(keys) => {
                    let mut args = vec!["pane", "send-keys", &id.pane];
                    args.extend(keys.iter().map(String::as_str));
                    ack(run(&args))
                }
                Action::Interrupt => ack(run(&["pane", "send-keys", &id.pane, "ctrl+c"])),
                Action::Close => ack(run(&["pane", "close", &id.pane])),
                Action::Rename(text) => ack(run(&["pane", "rename", &id.pane, &text])),
                Action::Focus => {
                    let workspace = field(&actual, "workspace_id")?;
                    let tab = field(&actual, "tab_id")?;
                    if run(&["workspace", "focus", workspace]).is_err()
                        || self.verify(saved).is_err()
                    {
                        return Ok(Receipt::uncertain(
                            "Workspace focus is unconfirmed; tab focus was not submitted",
                        ));
                    }
                    if run(&["tab", "focus", tab]).is_err() {
                        return Ok(Receipt::uncertain("Tab focus is unconfirmed"));
                    }
                    Ok(Receipt::accepted(
                        "Workspace/tab focused. Select the inner pane in the Herdr client.",
                    ))
                }
            }
        }
    }
    pub fn spawn(
        &self,
        parent: &Value,
        launch: &LaunchPlan,
        placement: Placement,
    ) -> Result<Receipt> {
        let (placement, direction) = match placement {
            Placement::Right => (Placement::Split, "right"),
            other => (other, "below"),
        };
        self.spawn_at(parent, launch, placement, direction)
    }
    pub fn spawn_at(
        &self,
        parent: &Value,
        launch: &LaunchPlan,
        placement: Placement,
        direction: &str,
    ) -> Result<Receipt> {
        if !["above", "below", "left", "right"].contains(&direction) {
            return Err("Unsupported split direction".into());
        }
        validate_launch(launch)?;
        let actual = self.verify(parent)?;
        let id = identity(&actual)?;
        if id.backend != Backend::Native
            && ["workspace_id", "tab_id", "window_id"].iter().any(|key| {
                parent
                    .get(*key)
                    .and_then(Value::as_str)
                    .is_some_and(|v| !v.is_empty() && actual[*key] != v)
            })
        {
            return Err(
                "The destination moved to a different workspace or tab. Refresh and choose again."
                    .into(),
            );
        }
        if id.backend == Backend::Native {
            let workspace = field(&actual, "workspace_id").unwrap_or("local");
            let pane = super::native::start(
                launch,
                workspace,
                "Terminal",
                self.native_launch_cols,
                self.native_launch_rows,
                self.native_scrollback_rows,
            )?;
            return Ok(Receipt {
                state: ReceiptState::Accepted,
                message: "Native terminal started".into(),
                terminal: Some(pane),
            });
        }
        #[cfg(unix)]
        let binary = launch
            .binary
            .to_str()
            .ok_or("Executable path is not UTF-8")?;
        let cwd = launch
            .cwd
            .to_str()
            .ok_or("Working directory is not UTF-8")?;
        if id.backend == Backend::Tmux {
            let target = if placement == Placement::Window {
                format!("{}:", field(&actual, "session_id")?)
            } else {
                id.pane.clone()
            };
            let mut args = vec![
                "-S".into(),
                id.endpoint.clone(),
                if placement == Placement::Window {
                    "new-window"
                } else {
                    "split-window"
                }
                .into(),
                "-d".into(),
                "-t".into(),
                target,
                "-c".into(),
                cwd.into(),
                "-P".into(),
                "-F".into(),
                "#{pane_id}".into(),
            ];
            if placement == Placement::Split {
                args.push(
                    if matches!(direction, "left" | "right") {
                        "-h"
                    } else {
                        "-v"
                    }
                    .into(),
                );
                if matches!(direction, "above" | "left") {
                    args.push("-b".into());
                }
            }
            let shell = is_interactive_shell(launch);
            if shell {
                // A new tmux pane already starts the default interactive shell.
                // Do not detach it, and do not replace that shell with a
                // non-interactive wrapper.
                args.retain(|arg| arg != "-d");
            }
            // Multiple command arguments select tmux's direct executable mode.
            // Clear the server environment before installing the complete,
            // explicitly sanitized launch environment. Never inherit bot tokens.
            #[cfg(unix)]
            if !shell {
                args.extend(["--".into(), "/usr/bin/env".into(), "-i".into()]);
                for (key, value) in &launch.environment {
                    args.push(format!("{key}={value}"));
                }
                args.push(binary.into());
                args.extend(launch.args.clone());
            }
            #[cfg(windows)]
            if !shell {
                args.push("--".into());
                args.extend(super::windows_launch::argv(launch)?);
            }
            let pane = match self.query(
                &self.tmux,
                &args.iter().map(String::as_str).collect::<Vec<_>>(),
            ) {
                Ok(p) => p.trim().to_owned(),
                Err(_) => {
                    return Ok(Receipt::uncertain(
                        "Pane creation is unconfirmed; inspect the workspace before retrying",
                    ));
                }
            };
            let inventory = match self.tmux_inventory(&id.endpoint) {
                Ok(i) => i,
                Err(_) => {
                    return Ok(Receipt::uncertain(
                        "Pane was requested but its identity could not be confirmed",
                    ));
                }
            };
            let created = inventory["panes"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|p| p["pane_id"] == pane && p["terminal_id"] != actual["terminal_id"])
                .cloned();
            match created {Some(terminal)=>Ok(Receipt {state:ReceiptState::Submitted,message:"Launch submitted in a new pane; login and session availability are not confirmed".into(),terminal:Some(terminal)}),None=>Ok(Receipt::uncertain("New pane identity is unconfirmed; inspect the workspace before retrying"))}
        } else {
            if placement != Placement::Split {
                return Err("Herdr session launches require a split destination".into());
            }
            let split = match self.herdr_result(
                &id.endpoint,
                &[
                    "pane",
                    "split",
                    "--pane",
                    &id.pane,
                    "--direction",
                    if matches!(direction, "left" | "right") {
                        "right"
                    } else {
                        "down"
                    },
                    "--cwd",
                    cwd,
                ],
            ) {
                Ok(v) => v,
                Err(_) => {
                    return Ok(Receipt::uncertain(
                        "Pane creation is unconfirmed; inspect the workspace before retrying",
                    ));
                }
            };
            let mut pane = match split.get("pane").and_then(Value::as_object).cloned() {
                Some(p) => p,
                None => return Ok(Receipt::uncertain("New pane identity is missing")),
            };
            pane.insert("backend".into(), "herdr".into());
            pane.insert("session".into(), id.endpoint.clone().into());
            let pane = Value::Object(pane);
            let created = identity(&pane)?;
            if created.generation == id.generation {
                return Ok(Receipt::uncertain("Server did not create a new terminal"));
            }
            if matches!(direction, "above" | "left")
                && super::pane_swap::apply(self, &pane, &actual).is_err()
            {
                return Ok(Receipt {
                    state: ReceiptState::Unconfirmed,
                    message: format!(
                        "New pane {} exists; requested position is unconfirmed. Inspect before retrying.",
                        created.pane
                    ),
                    terminal: Some(pane),
                });
            }
            self.launch_created_herdr(&pane, launch)
        }
    }
    // A shell may briefly run startup helpers. Poll read-only observations
    // of the same generation until the original shell owns the foreground.
    // Never repeat split or run, even after an uncertain transport reply.
    fn wait_for_herdr_shell(&self, pane: &Value) -> Result<Value> {
        use std::time::{Duration, Instant};
        let id = identity(pane)?;
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut original = None;
        let mut ready = false;
        loop {
            let actual = self.verify_generation(pane)?;
            let info =
                self.herdr_result(&id.endpoint, &["pane", "process-info", "--pane", &id.pane])?;
            let info = &info["process_info"];
            if info.get("pane_id").is_some_and(|p| p != &id.pane) {
                return Err("Shell pane changed".into());
            }
            if let Some(pid) = info["shell_pid"].as_u64().filter(|n| *n > 0) {
                if *original.get_or_insert(pid) != pid
                    || actual["pid"].as_u64().is_some_and(|n| n != pid)
                {
                    return Err("Shell process changed".into());
                }
                let idle = info["foreground_processes"].as_array().is_some_and(|rows| {
                    rows.len() == 1
                        && rows[0]["pid"].as_u64() == Some(pid)
                        && rows[0]["name"]
                            .as_str()
                            .is_none_or(|name| shell_name(name.trim_start_matches('-')))
                });
                if idle && ready {
                    let verified = self.verify_generation(pane)?;
                    if verified["agent"]
                        .as_str()
                        .is_some_and(|name| !name.is_empty() && !shell_name(name))
                    {
                        return Err("The new pane is already running a tool".into());
                    }
                    return Ok(verified);
                }
                ready = idle;
            } else {
                ready = false;
            }
            if Instant::now() >= deadline {
                return Err("Shell is busy".into());
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    }
    /// Herdr creates a shell in the requested directory for splits, tabs and
    /// workspaces. Only a separate command needs a foreground check and run.
    pub fn launch_created_herdr(&self, pane: &Value, launch: &LaunchPlan) -> Result<Receipt> {
        validate_launch(launch)?;
        let created = identity(pane)?;
        if created.backend != Backend::Herdr {
            return Err("Expected a new Herdr shell".into());
        }
        if is_interactive_shell(launch)
            && (launch.args.is_empty()
                || launch.args == ["-i"]
                || launch.args == ["-NoLogo", "-NoProfile"])
        {
            // Startup scripts can briefly own the foreground. Replacing the
            // shell here would race those scripts and discard its environment.
            return Ok(Receipt {
                state: ReceiptState::Accepted,
                message: "New terminal opened".into(),
                terminal: Some(pane.clone()),
            });
        }
        let mut sent = false;
        let run = (|| -> Result<()> {
            let actual = self.wait_for_herdr_shell(pane)?;
            #[cfg(windows)]
            let _ = actual;
            #[cfg(unix)]
            let command = {
                let mut words = vec!["/usr/bin/env".to_owned(), "-i".to_owned()];
                for (key, value) in &launch.environment {
                    if !key.starts_with("HERDR_") {
                        words.push(format!("{key}={value}"));
                    }
                }
                // The new agent must report to the child pane, never its parent.
                words.push("HERDR_ENV=1".into());
                words.push(format!("HERDR_PANE_ID={}", created.pane));
                words.push(format!("HERDR_SESSION={}", created.endpoint));
                for (field, key) in [
                    ("workspace_id", "HERDR_WORKSPACE_ID"),
                    ("tab_id", "HERDR_TAB_ID"),
                ] {
                    if let Some(value) = actual[field].as_str() {
                        words.push(format!("{key}={value}"));
                    }
                }
                words.push(
                    launch
                        .binary
                        .to_str()
                        .ok_or("Executable path is not UTF-8")?
                        .into(),
                );
                words.extend(launch.args.clone());
                let command = words
                    .iter()
                    .map(|w| shell_quote(w))
                    .collect::<Vec<_>>()
                    .join(" ");
                let command = format!(
                    "cd {} && exec {}",
                    shell_quote(launch.cwd.to_str().ok_or("Project path is not UTF-8")?),
                    command
                );
                command
            };
            #[cfg(windows)]
            let command = super::windows_launch::command(launch)?;
            sent = true;
            self.herdr_result(&created.endpoint, &["pane", "run", &created.pane, &command])?;
            Ok(())
        })();
        Ok(Receipt {
            state: if run.is_ok() {
                ReceiptState::Submitted
            } else {
                ReceiptState::Unconfirmed
            },
            message: match run {
                Ok(()) => format!(
                    "Command submitted to {}. Waiting for the harness to report its own session.",
                    created.pane
                ),
                Err(_) if sent => format!(
                    "Command delivery to {} is unconfirmed. Inspect the pane before retrying.",
                    created.pane
                ),
                Err(_) => format!(
                    "Pane {} opened, but its shell was not verified. No command was sent.",
                    created.pane
                ),
            },
            terminal: Some(pane.clone()),
        })
    }
}
pub(crate) fn is_interactive_shell(launch: &LaunchPlan) -> bool {
    let Some(name) = launch.binary.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    shell_name(name)
}
fn shell_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    matches!(
        name,
        "sh" | "bash" | "zsh" | "fish" | "dash" | "pwsh" | "powershell" | "cmd"
    )
}
pub(crate) fn validate_launch(launch: &LaunchPlan) -> Result<()> {
    validate_environment(&launch.environment)?;
    if !launch.binary.is_absolute()
        || !launch.cwd.is_dir()
        || launch.args.len() > 128
        || launch
            .args
            .iter()
            .any(|a| a.len() > 64000 || a.contains('\0'))
    {
        return Err("Invalid native launch plan".into());
    }
    Ok(())
}

fn ack<T>(result: Result<T>) -> Result<Receipt> {
    Ok(match result {
        Ok(_) => Receipt::accepted("Action accepted"),
        Err(_) => Receipt::uncertain(
            "Action outcome is unconfirmed; inspect the terminal before retrying",
        ),
    })
}
#[cfg(unix)]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn previews_preserve_rgb_but_exports_stay_plain() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let dir =
            std::env::temp_dir().join(format!("daedalus-color-preview-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let binary = dir.join("herdr");
        fs::write(
            &binary,
            r#"#!/bin/sh
case "$4" in
get) printf '%s\n' '{"pane":{"pane_id":"pane","terminal_id":"generation"}}' ;;
read)
  for arg in "$@"; do
    if [ "$arg" = '--ansi' ]; then printf '\033[38;2;12;34;56mcolored\033[0m\n'; exit; fi
  done
  printf 'colored\n' ;;
*) exit 1 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        let adapter = Terminals {
            herdr: binary,
            ..Terminals::default()
        };
        let pane = json!({"backend":"herdr","session":"fixture","pane_id":"pane","terminal_id":"generation"});
        assert_eq!(adapter.capture(&pane, 20).unwrap(), "colored\n");
        assert_eq!(
            adapter.preview(&pane, 20).unwrap(),
            "\x1b[38;2;12;34;56mcolored\x1b[0m\n"
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn herdr_waits_for_startup_then_submits_once_with_the_child_identity() {
        use std::{collections::BTreeMap, fs, os::unix::fs::PermissionsExt};
        let d = std::env::temp_dir().join(format!("daedalus-shell-ready-{}", std::process::id()));
        fs::create_dir(&d).unwrap();
        let executable = d.join("herdr");
        fs::write(
            &executable,
            r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
case "$4" in
  get) echo '{"pane":{"pane_id":"new","terminal_id":"fresh","workspace_id":"w","tab_id":"t"}}' ;;
  process-info)
    if [ ! -e startup ]; then
      touch startup
      echo '{"process_info":{"pane_id":"new","shell_pid":3,"foreground_processes":[{"pid":4}]}}'
    elif [ -e replaced ]; then
      echo '{"process_info":{"pane_id":"new","shell_pid":7,"foreground_processes":[{"pid":7}]}}'
    else
      echo '{"process_info":{"pane_id":"new","shell_pid":3,"foreground_processes":[{"pid":3}]}}'
    fi ;;
  run) echo "$6" >> submitted; exit 1 ;;
  *) exit 2 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let adapter = Terminals {
            herdr: executable,
            ..Terminals::default()
        };
        let launch = LaunchPlan {
            operation: crate::core::checkpoints::Operation::NativeFork,
            binary: d.join("fixture"),
            cwd: d.clone(),
            args: vec!["--fork-session".into()],
            environment: BTreeMap::from([
                ("HOME".into(), d.display().to_string()),
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("HERDR_PANE_ID".into(), "parent".into()),
            ]),
        };
        let pane =
            json!({"backend":"herdr","session":"work","pane_id":"new","terminal_id":"fresh"});
        let receipt = adapter.launch_created_herdr(&pane, &launch).unwrap();
        assert_eq!(receipt.state, ReceiptState::Unconfirmed);
        assert!(receipt.message.contains("delivery"));
        let command = fs::read_to_string(d.join("submitted")).unwrap();
        assert!(
            command.contains("HERDR_PANE_ID=new")
                && command.contains("HERDR_ENV=1")
                && command.contains("HERDR_SESSION=work")
                && !command.contains("parent")
        );
        assert_eq!(command.lines().count(), 1);
        fs::remove_file(d.join("startup")).unwrap();
        fs::write(d.join("replaced"), "").unwrap();
        let receipt = adapter.launch_created_herdr(&pane, &launch).unwrap();
        assert!(receipt.message.contains("No command was sent"));
        assert_eq!(fs::read_to_string(d.join("submitted")).unwrap(), command);
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn herdr_spawn_clears_server_environment_and_preserves_literal_values() {
        use std::{collections::BTreeMap, fs, os::unix::fs::PermissionsExt};
        let dir =
            std::env::temp_dir().join(format!("daedalus-herdr-spawn-mock-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let output = dir.join("child-output");
        let command_log = dir.join("command");
        let child = dir.join("fake-agent");
        fs::write(&child, format!("#!/bin/sh\nprintf '%s\\n' \"${{BOT_SECRET-unset}}\" \"$HOME\" \"$TERM\" \"$LANG\" \"$1\" > '{}'\n",output.display())).unwrap();
        fs::set_permissions(&child, fs::Permissions::from_mode(0o700)).unwrap();
        let executable = dir.join("herdr");
        let script = format!(
            "#!/bin/sh\nexport BOT_SECRET=server-only\ncase \"$4\" in\nget) if [ \"$5\" = parent ]; then printf '%s\\n' '{{\"pane\":{{\"pane_id\":\"parent\",\"terminal_id\":\"old\"}}}}'; else printf '%s\\n' '{{\"pane\":{{\"pane_id\":\"new\",\"terminal_id\":\"new-uuid\"}}}}'; fi ;;\nsplit) printf '%s\\n' '{{\"pane\":{{\"pane_id\":\"new\",\"terminal_id\":\"new-uuid\"}}}}' ;;\nprocess-info) printf '%s\\n' '{{\"process_info\":{{\"shell_pid\":77,\"foreground_processes\":[{{\"pid\":77}}]}}}}' ;;\nrun) printf '%s' \"$6\" > '{}'; /bin/sh -c \"$6\" || exit 1; printf '{{}}\\n' ;;\nesac\n",
            command_log.display()
        );
        fs::write(&executable, script).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let adapter = Terminals {
            herdr: executable,
            ..Terminals::default()
        };
        let literal = "$(touch never); 'literal value'";
        let launch = LaunchPlan {
            binary: child,
            args: vec![literal.into()],
            environment: BTreeMap::from([
                ("HOME".into(), dir.to_string_lossy().into_owned()),
                (
                    "PATH".into(),
                    crate::test_support::path("/usr/bin:/bin").into(),
                ),
                ("TERM".into(), "xterm-256color".into()),
                ("LANG".into(), literal.into()),
            ]),
            cwd: dir.clone(),
            operation: crate::core::checkpoints::Operation::Resume,
        };
        let parent =
            json!({"backend":"herdr","session":"work","pane_id":"parent","terminal_id":"old"});
        let receipt = adapter.spawn(&parent, &launch, Placement::Split).unwrap();
        assert_eq!(receipt.state, ReceiptState::Submitted);
        let captured = fs::read_to_string(output).unwrap();
        let rows: Vec<_> = captured.lines().collect();
        assert_eq!(
            rows,
            vec![
                "unset",
                dir.to_str().unwrap(),
                "xterm-256color",
                literal,
                literal
            ]
        );
        assert!(
            fs::read_to_string(command_log)
                .unwrap()
                .contains(" && exec '/usr/bin/env' '-i' ")
        );
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn spawn_environment_must_be_explicit_and_well_formed() {
        use std::collections::BTreeMap;
        assert!(validate_environment(&BTreeMap::new()).is_err());
        let mut env = BTreeMap::from([
            (
                "HOME".into(),
                std::env::temp_dir().to_string_lossy().into_owned(),
            ),
            ("PATH".into(), crate::test_support::path("/usr/bin").into()),
        ]);
        assert!(validate_environment(&env).is_ok());
        env.insert("BAD=KEY".into(), "value".into());
        assert!(validate_environment(&env).is_err());
        env.remove("BAD=KEY");
        env.insert("PATH".into(), ".:/usr/bin".into());
        assert!(validate_environment(&env).is_err());
    }
    #[test]
    fn tmux_spawn_preserves_argument_boundaries() {
        use std::{collections::BTreeMap, fs, os::unix::fs::PermissionsExt};
        let dir =
            std::env::temp_dir().join(format!("daedalus-tmux-spawn-mock-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let proc_root = dir.join("proc");
        for pid in ["11", "22", "33"] {
            fs::create_dir_all(proc_root.join(pid)).unwrap();
            let mut fields = vec!["0"; 20];
            fields[19] = "100";
            fs::write(
                proc_root.join(pid).join("stat"),
                format!("{pid} (test) {}", fields.join(" ")),
            )
            .unwrap();
        }
        let fixture = |pane, pid| {
            [
                "work",
                "$1",
                "shell",
                "@1",
                pane,
                pid,
                "sh",
                "1",
                crate::test_support::path("/tmp"),
                "11",
                "Title",
                "/dev/pts/1",
                "",
                "0",
                "0",
                "80",
                "24",
                "0",
                "0",
                "0",
                "",
            ]
            .join("\t")
        };
        let executable = dir.join("tmux");
        let marker = dir.join("created");
        let log = dir.join("args");
        let script = format!(
            "#!/bin/sh\ncase \"$3\" in\nlist-panes) printf '%s\\n' '{}'; if [ -f '{}' ]; then printf '%s\\n' '{}'; fi ;;\nsplit-window) printf '%s\\0' \"$@\" > '{}'; : > '{}'; printf '%%2\\n' ;;\nesac\n",
            fixture("%1", "22"),
            marker.display(),
            fixture("%2", "33"),
            log.display(),
            marker.display()
        );
        fs::write(&executable, script).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let adapter = Terminals {
            tmux: executable,
            proc_root,
            ..Terminals::default()
        };
        let pane = json!({"backend":"tmux","socket":crate::test_support::path("/tmp/mock.sock"),"pane_id":"%1","terminal_id":"v2:11:100:22:100","session_id":"$1"});
        let literal = "$(touch never); a b";
        let launch = LaunchPlan {
            binary: "/opt/example-agent".into(),
            args: vec![literal.into()],
            environment: BTreeMap::from([
                ("HOME".into(), dir.to_string_lossy().into_owned()),
                (
                    "PATH".into(),
                    crate::test_support::path("/usr/bin:/bin").into(),
                ),
                ("TERM".into(), "xterm-256color".into()),
                ("LANG".into(), "$(touch never) 'literal'".into()),
            ]),
            cwd: dir.clone(),
            operation: crate::core::checkpoints::Operation::Resume,
        };
        let receipt = adapter.spawn(&pane, &launch, Placement::Split).unwrap();
        assert_eq!(receipt.state, ReceiptState::Submitted);
        assert_eq!(receipt.terminal.unwrap()["pane_id"], "%2");
        let bytes = fs::read(log).unwrap();
        let args: Vec<_> = bytes.split(|b| *b == 0).collect();
        assert!(args.contains(&literal.as_bytes()));
        assert!(args.contains(&b"/usr/bin/env".as_slice()));
        assert!(args.contains(&b"-i".as_slice()));
        assert!(args.contains(&b"LANG=$(touch never) 'literal'".as_slice()));
        assert!(!args.contains(&b"-e".as_slice()));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn tmux_revalidates_before_enter_and_sends_literal_text() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let dir =
            std::env::temp_dir().join(format!("daedalus-tmux-send-mock-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let proc_root = dir.join("proc");
        for pid in ["11", "22", "23"] {
            fs::create_dir_all(proc_root.join(pid)).unwrap();
            let mut fields = vec!["0"; 20];
            fields[19] = "100";
            fs::write(
                proc_root.join(pid).join("stat"),
                format!("{pid} (test) {}", fields.join(" ")),
            )
            .unwrap();
        }
        let marker = dir.join("changed");
        let log = dir.join("log");
        let executable = dir.join("tmux");
        let fixture = |pid| {
            [
                "work",
                "$1",
                "shell",
                "@1",
                "%1",
                pid,
                "sh",
                "1",
                crate::test_support::path("/tmp"),
                "11",
                "Title",
                "/dev/pts/1",
                "",
                "0",
                "0",
                "80",
                "24",
                "0",
                "0",
                "0",
                "",
            ]
            .join("\t")
        };
        let script = format!(
            "#!/bin/sh\ncase \"$3\" in\nlist-panes) if [ -f '{}' ]; then printf '%s\\n' '{}'; else printf '%s\\n' '{}'; fi ;;\nsend-keys) if [ \"$6\" = -l ]; then printf '%s' \"$8\" > '{}'; : > '{}'; else printf ENTER >> '{}'; fi ;;\nesac\n",
            marker.display(),
            fixture("23"),
            fixture("22"),
            log.display(),
            marker.display(),
            log.display()
        );
        fs::write(&executable, script).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let adapter = Terminals {
            tmux: executable,
            proc_root,
            ..Terminals::default()
        };
        let pane = json!({"backend":"tmux","socket":crate::test_support::path("/tmp/mock.sock"),"pane_id":"%1","terminal_id":"v2:11:100:22:100","session_id":"$1"});
        let text = "$(touch should-not-exist); 'quoted'";
        let receipt = adapter.action(&pane, Action::Send(text.into())).unwrap();
        assert_eq!(receipt.state, ReceiptState::Unconfirmed);
        assert_eq!(fs::read_to_string(log).unwrap(), text);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn invalid_keys_cannot_inject_options() {
        assert!(validate_keys(&["-a".into()]).is_err());
        assert!(validate_keys(&["Enter".into(), "C-c".into()]).is_ok());
    }
    #[test]
    fn shell_quote_keeps_commands_literal() {
        assert_eq!(shell_quote("a'$(touch x)"), "'a'\"'\"'$(touch x)'");
    }
    #[test]
    fn identity_change_after_text_prevents_enter() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let dir = std::env::temp_dir().join(format!("daedalus-send-mock-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let script = dir.join("herdr");
        let marker = dir.join("changed");
        let log = dir.join("log");
        let content = format!(
            "#!/bin/sh\nif [ \"$4\" = get ]; then\n if [ -f '{}' ]; then id=new; else id=old; fi\n printf '{{\"pane\":{{\"pane_id\":\"pane\",\"terminal_id\":\"%s\"}}}}\\n' \"$id\"\nelif [ \"$4\" = send-text ]; then\n : > '{}'\n printf 'text\\n' >> '{}'\nelif [ \"$4\" = send-keys ]; then\n printf 'ENTER\\n' >> '{}'\nfi\n",
            marker.display(),
            marker.display(),
            log.display(),
            log.display()
        );
        fs::write(&script, content).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let adapter = Terminals {
            herdr: script,
            ..Terminals::default()
        };
        let pane = json!({"backend":"herdr","session":"work","pane_id":"pane","terminal_id":"old"});
        let receipt = adapter.action(&pane, Action::Send("hello".into())).unwrap();
        assert_eq!(receipt.state, ReceiptState::Unconfirmed);
        assert_eq!(fs::read_to_string(log).unwrap(), "text\n");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn directional_shell_splits_keep_new_identity_and_verify_above_swaps() {
        use std::{collections::BTreeMap, fs, os::unix::fs::PermissionsExt};
        let dir = std::env::temp_dir().join(format!(
            "daedalus-shell-placement-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let binary = dir.join("herdr");
        let script=r#"#!/bin/sh
printf '%s\n' "$*" >> '@ROOT@/calls'
case "$4" in
get)
 if [ "$5" = parent ]; then printf '%s\n' '{"pane":{"pane_id":"parent","terminal_id":"old","workspace_id":"w","tab_id":"t","pid":1}}'
 else printf '%s\n' '{"pane":{"pane_id":"child","terminal_id":"new","workspace_id":"w","tab_id":"t","pid":2}}'; fi ;;
split) printf '%s\n' '{"pane":{"pane_id":"child","terminal_id":"new","workspace_id":"w","tab_id":"t","pid":2}}' ;;
layout) printf '%s\n' '{"layout":{"area":{"x":0,"y":0,"width":80,"height":24},"tab_id":"t","workspace_id":"w","panes":[{"pane_id":"parent","rect":{"x":0,"y":0,"width":80,"height":12}},{"pane_id":"child","rect":{"x":0,"y":12,"width":80,"height":12}}]}}' ;;
swap) printf '%s\n' '{"swap":{"changed":true,"source_pane_id":"child","target_pane_id":"parent","layout":{"area":{"x":0,"y":0,"width":80,"height":24},"tab_id":"t","workspace_id":"w","panes":[{"pane_id":"child","rect":{"x":0,"y":0,"width":80,"height":12}},{"pane_id":"parent","rect":{"x":0,"y":12,"width":80,"height":12}}]}}}' ;;
*) exit 1 ;;
esac
"#.replace("@ROOT@",&dir.to_string_lossy());
        fs::write(&binary, script).unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        let adapter = Terminals {
            herdr: binary,
            ..Terminals::default()
        };
        let parent = json!({"backend":"herdr","session":"fixture","pane_id":"parent","terminal_id":"old","workspace_id":"w","tab_id":"t","cwd":dir});
        let launch = LaunchPlan {
            binary: "/bin/sh".into(),
            args: vec!["-i".into()],
            environment: BTreeMap::from([
                ("HOME".into(), dir.to_string_lossy().into_owned()),
                ("PATH".into(), "/usr/bin:/bin".into()),
            ]),
            cwd: dir.clone(),
            operation: crate::core::checkpoints::Operation::Handoff,
        };
        let mut moved = parent.clone();
        moved["tab_id"] = json!("changed");
        assert!(adapter.spawn(&moved, &launch, Placement::Right).is_err());
        assert!(
            !fs::read_to_string(dir.join("calls"))
                .unwrap()
                .contains("pane split")
        );
        for direction in ["below", "above", "left", "right"] {
            fs::write(dir.join("calls"), "").unwrap();
            let receipt = if direction == "right" {
                adapter.spawn(&parent, &launch, Placement::Right)
            } else {
                adapter.spawn_at(&parent, &launch, Placement::Split, direction)
            }
            .unwrap();
            assert_eq!(receipt.state, ReceiptState::Accepted);
            assert_eq!(receipt.terminal.as_ref().unwrap()["terminal_id"], "new");
            let calls = fs::read_to_string(dir.join("calls")).unwrap();
            assert_eq!(
                calls.lines().filter(|l| l.contains("pane split")).count(),
                1
            );
            assert_eq!(
                calls.lines().filter(|l| l.contains("pane swap")).count(),
                usize::from(matches!(direction, "above" | "left"))
            );
            assert!(calls.contains(if matches!(direction, "left" | "right") {
                "--direction right"
            } else {
                "--direction down"
            }));
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
