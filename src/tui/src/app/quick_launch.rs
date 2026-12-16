//! Interactive entry points using the same launch plans and instance profiles as Manage.
use super::{config::ControlConfig, native_terminal, startup, workspace_actions};
use crate::{core::layouts, platform};
use std::{
    io::{self, IsTerminal, Write},
    path::PathBuf,
};
type Result<T> = std::result::Result<T, String>;

fn instance(args: &[String]) -> Result<(PathBuf, PathBuf)> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let instance = startup::Launch::resolve(args, &cwd, |key| std::env::var_os(key))?;
    Ok((
        instance.directory.ok_or("A local instance is required")?,
        cwd,
    ))
}

pub fn launch(tool: &str, args: &[String]) -> Result<()> {
    if args == ["--help"] || args == ["-h"] {
        println!(
            "daedalus {tool} [--config-dir DIR]\nStart and attach in the current folder using the selected instance profile. Ctrl+] then D detaches."
        );
        return Ok(());
    }
    let (directory, cwd) = instance(args)?;
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("Interactive launch requires a terminal".into());
    }
    let config = match layouts::read_private(&directory.join("control.json"))? {
        Some(bytes) => ControlConfig::parse(&bytes)?,
        None => ControlConfig::fresh(&cwd)?,
    };
    let env = platform::environment();
    let mut plan = workspace_actions::launch_plan(
        if tool == "bash" { "shell" } else { tool },
        &cwd,
        &config,
        &env,
    )?;
    if tool == "bash" {
        #[cfg(windows)]
        {
            plan.binary = std::env::split_paths(env.get("PATH").map(String::as_str).unwrap_or(""))
                .filter(|p| p.is_absolute())
                .map(|p| p.join("bash.exe"))
                .find(|p| p.is_file())
                .ok_or("Install Bash and add bash.exe to PATH, or use daedalus shell")?;
        }
        #[cfg(unix)]
        if plan.binary.file_name().and_then(|v| v.to_str()) != Some("bash") {
            return Err("Bash is unavailable; install Bash or use daedalus shell".into());
        }
        plan.args = vec!["-i".into()];
    } else {
        super::gateway::wrap(
            &directory,
            tool,
            &mut plan,
            &std::env::current_exe().map_err(|e| e.to_string())?,
        )?;
    }
    let workspace = cwd
        .file_name()
        .and_then(|v| v.to_str())
        .filter(|v| v.len() <= 80 && !v.chars().any(char::is_control))
        .unwrap_or("Workspace");
    let mut argv = vec![
        plan.binary
            .to_str()
            .ok_or("Executable path must be UTF-8")?
            .into(),
    ];
    argv.extend(plan.args);
    let info = native_terminal::start(native_terminal::StartOptions {
        name: tool.into(),
        workspace: workspace.into(),
        cwd,
        argv,
        environment: Some(plan.environment),
        cols: config.runtime.shell_cols,
        rows: config.runtime.shell_rows,
        scrollback_rows: config.runtime.native_scrollback_rows,
    })?;
    native_terminal::attach(&info.id, &info.generation)
}

pub fn identity(args: &[String], out: &mut impl Write) -> Result<()> {
    const HELP: &str = "daedalus identity [show | name NAME | profile TOOL DIRECTORY_OR_inherit] [--config-dir DIR]\nManage the default instance name and native account profile directories. Use agent-identity for reviewed Armonia terminal renames.";
    if args == ["--help"] || args == ["-h"] {
        return writeln!(out, "{HELP}").map_err(|e| e.to_string());
    }
    let mut positions = Vec::new();
    let mut flags = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--config-dir" {
            flags.extend([arg.clone(), it.next().ok_or("Missing directory")?.clone()]);
        } else {
            positions.push(arg.as_str());
        }
    }
    let (directory, _) = instance(&flags)?;
    let dir = directory
        .to_str()
        .ok_or("Configuration path must be UTF-8")?;
    let (key, value) = match positions.as_slice() {
        [] | ["show"] => {
            let config = ControlConfig::parse(
                &layouts::read_private(&directory.join("control.json"))?
                    .ok_or("Run daedalus setup to create an instance")?,
            )?;
            let env = platform::environment();
            let mut profiles = std::collections::BTreeMap::new();
            for tool in crate::adapters::harnesses::tools() {
                profiles.insert(
                    tool.id,
                    crate::adapters::harnesses::profile_directory(&tool, &env, &config.profiles)?,
                );
            }
            return writeln!(out,"{}",serde_json::json!({"instance":config.agent_name,"workspace":config.agent_home,"profiles":profiles})).map_err(|e|e.to_string());
        }
        ["name", value] => ("agent_name".into(), *value),
        ["profile", tool, value] if crate::adapters::harnesses::tool(tool).is_some() => {
            (format!("profiles.{tool}"), *value)
        }
        _ => return Err(HELP.into()),
    };
    super::cli::run(
        &[
            "set",
            "--config-dir",
            dir,
            "--key",
            &key,
            "--value",
            value,
            "--apply",
        ]
        .map(String::from),
        out,
    )
}

pub fn tmux_profile(args: &[String], out: &mut impl Write) -> Result<()> {
    const PROFILE: &str = include_str!("../../../../config/daedalus.tmux.conf");
    if args == ["show"] {
        return write!(out, "{PROFILE}").map_err(|e| e.to_string());
    }
    if args.is_empty() || args == ["--help"] || args == ["-h"] {
        return writeln!(out,"daedalus tmux-profile show|install|start\ninstall writes the managed profile and prints its path. start opens it on the separate daedalus tmux server. Use daedalus setup to install missing tmux or Herdr.").map_err(|e|e.to_string());
    }
    if !matches!(args,[v] if v=="install" || v=="start") {
        return Err("Use tmux-profile --help".into());
    }
    if !cfg!(unix) {
        return Err(
            "The tmux profile requires Unix tmux; use the built-in terminal on Windows".into(),
        );
    }
    let home = std::env::var_os("HOME").ok_or("HOME unavailable")?;
    let path = PathBuf::from(home).join(".config/daedalus/tmux/daedalus.conf");
    layouts::write_private(&path, PROFILE.as_bytes())?;
    if args == ["install"] {
        return writeln!(out, "{}", path.display()).map_err(|e| e.to_string());
    }
    let status = std::process::Command::new("tmux")
        .env_remove("TMUX")
        .args(["-L", "daedalus", "-f"])
        .arg(path)
        .args(["new-session", "-A", "-s", "daedalus"])
        .status()
        .map_err(|_| "tmux unavailable; open daedalus setup and select tmux")?;
    if !status.success() {
        return Err("tmux could not attach to the Daedalus session".into());
    }
    Ok(())
}
