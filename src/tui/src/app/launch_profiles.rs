//! Private launch presets select an executable for an existing harness.
//! A display name is never a session selector or an account credential.
use crate::core::{checkpoints::LaunchPlan, layouts};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    pub name: String,
    pub harness: String,
    pub program: PathBuf,
    pub sha256: String,
    #[serde(default)]
    pub history: Vec<PathBuf>,
}
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Pin {
    pub display_name: String,
    pub path: PathBuf,
    pub sha256: String,
}
#[derive(Default, Clone, Debug)]
pub struct Catalog {
    pub claude_full: bool,
    pub presets: Vec<Preset>,
    pub pins: BTreeMap<String, Pin>,
}
#[derive(Default, Clone, Debug)]
pub struct Choice {
    pub claude_full: bool,
    pub preset: Option<Preset>,
    pub identity: Option<(String, Pin)>,
}

fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = std::fs::symlink_metadata(path)
            && (meta.uid() != unsafe { libc::geteuid() }
                || meta.mode() & 0o022 != 0
                || !meta.is_file())
        {
            return Err(
                "Launch profiles must be owned and writable only by the current user".into(),
            );
        }
    }
    layouts::read_private_limit(path, 262144)
}
fn verify(path: &Path, sha: &str) -> Result<()> {
    let bytes = read(path)?.ok_or("Pinned file missing")?;
    if bytes.is_empty() || format!("{:x}", Sha256::digest(&bytes)) != sha {
        return Err("Pinned launcher or identity changed. Review it before launching.".into());
    }
    Ok(())
}
fn label(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 96 && !s.chars().any(char::is_control)
}
impl Catalog {
    pub fn load(directory: &Path) -> Result<Self> {
        let presets: Vec<Preset> = read(&directory.join("launch-profiles.json"))?
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()
            .map_err(|_| "Invalid launch-profiles.json")?
            .unwrap_or_default();
        let pins: BTreeMap<String, Pin> = read(&directory.join("identity-pins.json"))?
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()
            .map_err(|_| "Invalid identity-pins.json")?
            .unwrap_or_default();
        if presets.len() > 32 || pins.len() > 64 {
            return Err("Too many launch profiles".into());
        }
        let mut names = std::collections::BTreeSet::new();
        let mut roots = std::collections::BTreeSet::new();
        for p in &presets {
            if !matches!(p.harness.as_str(), "codex" | "claude")
                || !label(&p.name)
                || !names.insert(&p.name)
                || !p.program.is_absolute()
                || p.history
                    .iter()
                    .any(|r| !r.is_absolute() || !roots.insert((&p.harness, r)))
            {
                return Err("Invalid or ambiguous launch profile".into());
            }
        }
        if pins.iter().any(|(key, p)| {
            key.is_empty()
                || key.len() > 64
                || !key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
                || !label(&p.display_name)
                || !p.path.is_absolute()
        }) {
            return Err("Invalid identity pin".into());
        }
        let claude_full = match read(&directory.join("launch-permissions.json"))? {
            None => false,
            Some(bytes) => {
                let setting: serde_json::Value = serde_json::from_slice(&bytes)
                    .map_err(|_| "Invalid launch-permissions.json")?;
                if setting != serde_json::json!({"claude":"full"}) {
                    return Err("Unsupported launch-permissions.json setting".into());
                }
                true
            }
        };
        Ok(Self {
            presets,
            pins,
            claude_full,
        })
    }
}
impl Choice {
    pub fn active(&self) -> bool {
        self.claude_full || self.preset.is_some() || self.identity.is_some()
    }
    pub fn apply(&self, directory: &Path, harness: &str, launch: &mut LaunchPlan) -> Result<()> {
        if !self.active() {
            return Ok(());
        }
        let current = Catalog::load(directory)?;
        if self.claude_full {
            if harness != "claude" || !current.claude_full {
                return Err("Claude permissions changed. Review the launch again.".into());
            }
            super::permissions::apply("claude@full", &mut launch.args)?;
            // Handoffs can have a positional prompt. Put the permission switch first.
            launch.args.rotate_right(1);
        }
        if let Some(preset) = &self.preset {
            if preset.harness != harness || !current.presets.contains(preset) {
                return Err("Launch profile changed. Choose it again.".into());
            }
            verify(&preset.program, &preset.sha256)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if std::fs::metadata(&preset.program)
                    .map_err(|_| "Launcher unavailable")?
                    .permissions()
                    .mode()
                    & 0o100
                    == 0
                {
                    return Err("Launch profile program is not executable".into());
                }
            }
            launch.binary = preset.program.clone();
        }
        if let Some((id, pin)) = &self.identity {
            if current.pins.get(id) != Some(pin) {
                return Err("Identity changed. Choose it again.".into());
            }
            verify(&pin.path, &pin.sha256)?;
            let path = pin.path.to_str().ok_or("Identity path must be UTF-8")?;
            let args = match harness {
                "claude" => ["--append-system-prompt-file".into(), path.into()],
                "codex" => [
                    "-c".into(),
                    format!("model_instructions_file={}", toml_edit::Value::from(path)),
                ],
                _ => return Err("Unsupported identity adapter".into()),
            };
            launch.args.splice(0..0, args);
            launch
                .environment
                .insert("DAEDALUS_AGENT_PROFILE".into(), id.clone());
            launch
                .environment
                .insert("DAEDALUS_IDENTITY_SHA256".into(), pin.sha256.clone());
        }
        crate::adapters::terminal_actions::validate_launch(launch)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::core::checkpoints::Operation;
    use std::{fs, os::unix::fs::PermissionsExt};
    #[test]
    fn claude_permission_override_is_private_explicit_and_checked_again_before_spawn() {
        let d = std::env::temp_dir().join(format!("daedalus-permission-{}", std::process::id()));
        fs::create_dir(&d).unwrap();
        let file = d.join("launch-permissions.json");
        assert!(!Catalog::load(&d).unwrap().claude_full);
        fs::write(&file, br#"{"claude":"full"}"#).unwrap();
        let choice = Choice {
            claude_full: Catalog::load(&d).unwrap().claude_full,
            ..Default::default()
        };
        let mut launch = LaunchPlan {
            operation: Operation::NativeFork,
            binary: d.join("claude"),
            cwd: d.clone(),
            args: [
                "--permission-mode",
                "auto",
                "--model",
                "deepseek",
                "--resume",
                "sid",
                "--fork-session",
                "--permission-mode=auto",
                "--dangerously-skip-permissions",
            ]
            .map(String::from)
            .to_vec(),
            environment: BTreeMap::from([
                ("HOME".into(), d.display().to_string()),
                ("PATH".into(), "/bin".into()),
            ]),
        };
        choice.apply(&d, "claude", &mut launch).unwrap();
        assert_eq!(
            launch.args,
            [
                "--dangerously-skip-permissions",
                "--model",
                "deepseek",
                "--resume",
                "sid",
                "--fork-session"
            ]
        );
        launch.operation = Operation::Handoff;
        launch.args = vec!["Read the handoff".into()];
        choice.apply(&d, "claude", &mut launch).unwrap();
        assert_eq!(
            launch.args,
            ["--dangerously-skip-permissions", "Read the handoff"]
        );
        assert!(choice.apply(&d, "codex", &mut launch).is_err());
        fs::remove_file(file).unwrap();
        assert!(choice.apply(&d, "claude", &mut launch).is_err());
        fs::remove_dir(d).unwrap();
    }
    #[test]
    fn private_launcher_and_prompt_recheck_hashes_and_keep_arguments_separate() {
        let d = std::env::temp_dir().join(format!("daedalus-preset-{}", std::process::id()));
        fs::create_dir(&d).unwrap();
        let exe = d.join("tool");
        let text = d.join("role with spaces.md");
        fs::write(&exe, b"inert").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(&text, b"fixture instructions").unwrap();
        let digest = |file: &Path| format!("{:x}", Sha256::digest(fs::read(file).unwrap()));
        fs::write(d.join("launch-profiles.json"),serde_json::json!([{"name":"Local agent","program":exe,"sha256":digest(&exe),"harness":"codex"}]).to_string()).unwrap();
        fs::write(d.join("identity-pins.json"),serde_json::json!({"reviewer":{"display_name":"Reviewer","path":text,"sha256":digest(&text)}}).to_string()).unwrap();
        let mut catalog = Catalog::load(&d).unwrap();
        let mut choice = Choice {
            preset: catalog.presets.pop(),
            identity: catalog.pins.pop_first(),
            ..Default::default()
        };
        let mut launch = LaunchPlan {
            operation: Operation::NativeFork,
            binary: d.join("other"),
            args: vec!["fork".into(), "sid".into()],
            cwd: d.clone(),
            environment: BTreeMap::from([
                ("HOME".into(), d.display().to_string()),
                ("PATH".into(), "/bin".into()),
            ]),
        };
        choice.apply(&d, "codex", &mut launch).unwrap();
        assert_eq!(launch.binary, exe);
        assert!(launch.args[1].starts_with("model_instructions_file="));
        assert_eq!(launch.args[2..], ["fork", "sid"]);
        assert_eq!(launch.environment["DAEDALUS_AGENT_PROFILE"], "reviewer");
        fs::write(&exe, b"changed").unwrap();
        assert!(choice.apply(&d, "codex", &mut launch).is_err());
        choice.preset = None;
        choice.apply(&d, "claude", &mut launch).unwrap();
        assert_eq!(launch.args[0], "--append-system-prompt-file");
        assert_eq!(Path::new(&launch.args[1]), text);
        fs::write(&text, b"changed").unwrap();
        assert!(choice.apply(&d, "claude", &mut launch).is_err());
        fs::remove_dir_all(d).unwrap();
    }
}
