mod backdrop;
mod clipboard;
mod context_menu;
mod desk_observers;
mod embed;
mod graphics;
mod harness_icons;
mod hotkey_bar;
mod map;
mod map_nav;
mod model;
mod neon;
mod options;
mod select;
mod shortcuts;
#[cfg(test)]
mod test_support;
mod theme;
mod ui_scroll;
mod ui_text;
mod update_ui;
mod view;
use crossterm::{
    SynchronizedUpdate,
    event::{
        self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MouseEvent, MouseEventKind,
    },
    execute,
};
use embed::{Embed, Mode, Plan};
use model::{
    COMMANDS, Dialog, Kind, OVERVIEW, OptionsMenu, Order, Preview, Sizes, Snapshot, Splash, Split,
    Ui, View, WORKSPACES,
};
use options::Item;
use serde_json::{Value, json};
use std::{
    io::{self, BufReader, IsTerminal, Write},
    process::{Child, ChildStdin, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const PROTOCOL: u64 = 2;
const ACTION_WAIT: &str =
    "Still working on the previous action; press Enter again when it finishes";

/// Preserve the navigation that selected a request, including while queued.
struct PendingRequest {
    value: Value,
    navigation_revision: u64,
}
impl PendingRequest {
    fn new(ui: &Ui, value: Value) -> Self {
        Self {
            value,
            navigation_revision: ui.navigation_revision,
        }
    }
    fn send(self, ui: &mut Ui, host: &mut Host) -> io::Result<()> {
        if self.value["action"] != "terminal.attach" {
            ui.attach_click = None;
        }
        ui.begin_request(is_action(&self.value), self.navigation_revision);
        ui.opening_workspace = self.value["action"] == "project.home-shell";
        host.send(self.value)?;
        ui.busy = true;
        Ok(())
    }
}

struct Host {
    child: Child,
    input: ChildStdin,
}
impl Host {
    fn send(&mut self, mut value: Value) -> io::Result<()> {
        value["version"] = json!(PROTOCOL);
        writeln!(self.input, "{value}")?;
        self.input.flush()
    }
    /// Give the backend up to `limit` to finish its last request (saving
    /// the view on quit) and exit; whatever still runs is stopped on drop.
    fn wait_exit(&mut self, limit: Duration, poll: Duration) -> bool {
        let start = Instant::now();
        while start.elapsed() < limit {
            match self.child.try_wait() {
                Ok(Some(_)) | Err(_) => return true,
                Ok(None) => thread::sleep(poll.min(limit.saturating_sub(start.elapsed()))),
            }
        }
        false
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn parse_args(args: Vec<String>) -> io::Result<(bool, bool, Vec<String>)> {
    let mut restore = false;
    let mut setup = false;
    let mut backend = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "tui" | "popup" => {}
            "setup" => setup = true,
            "--restore-view" => restore = true,
            "--demo" => backend.push(arg),
            "--config-dir" => {
                backend.push(arg);
                backend.push(
                    args.next()
                        .ok_or_else(|| io::Error::other("--config-dir requires a path"))?,
                );
            }
            _ => {
                return Err(io::Error::other(
                    "Unknown UI option; use daedalus tui --help",
                ));
            }
        }
    }
    Ok((setup, restore, backend))
}

/// What the main loop does after an input event.
enum Step {
    Continue,
    Quit,
    Send(Value),
}

/// Command names are local metadata. Make them searchable before the first
/// inventory arrives so an early action can use the existing refresh queue.
fn initial_snapshot() -> Snapshot {
    Snapshot {
        catalog: daedalus_tui::app::registry::builtin()
            .catalog()
            .into_iter()
            .map(Into::into)
            .collect(),
        ..Snapshot::default()
    }
}

fn main() -> io::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // Herdr owns the PTY and its socket. Preserve the native CLI wire format,
    // inherited session and exit status, without starting UI discovery.
    let command = match args.as_slice() {
        [flag, _, command, ..] if flag == "--session" => Some(command.as_str()),
        [flag, command, ..] if flag.starts_with("--session=") => Some(command.as_str()),
        _ => args.first().map(String::as_str),
    };
    if matches!(command, Some("pane" | "api")) {
        let binary = daedalus_tui::adapters::terminals::default_herdr_binary();
        if binary.canonicalize().ok().as_ref() == Some(&std::env::current_exe()?) {
            return Err(io::Error::other("Herdr binary points back to Daedalus"));
        }
        let mut child = std::process::Command::new(binary);
        child.args(&args);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            return Err(child.exec());
        }
        #[cfg(windows)]
        std::process::exit(child.status()?.code().unwrap_or(1));
    }
    if args.first().is_some_and(|a| a == "orchestrate") {
        return daedalus_tui::app::orchestration::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if let Some(tool @ ("bash" | "claude" | "grok" | "codex")) = args.first().map(String::as_str) {
        return daedalus_tui::app::quick_launch::launch(tool, &args[1..]).map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "identity") {
        return daedalus_tui::app::quick_launch::identity(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "access") {
        return daedalus_tui::app::pane_access::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "tmux-profile") {
        return daedalus_tui::app::quick_launch::tmux_profile(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    let popup = args.first().is_some_and(|a| a == "popup");
    if args.first().is_some_and(|a| a == "herdr") {
        daedalus_tui::app::herdr_integration::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other)?;
        return Ok(());
    }
    #[cfg(windows)]
    let _service_log = if let [telegram, serve, flag, directory] = args.as_slice()
        && telegram == "telegram"
        && serve == "serve"
        && flag == "--config-dir"
    {
        Some(
            daedalus_tui::app::telegram_supervisor::attach_service_log(std::path::Path::new(
                directory,
            ))
            .map_err(io::Error::other)?,
        )
    } else {
        None
    };
    #[cfg(windows)]
    if args.first().is_some_and(|arg| arg == "uninstall") {
        if args != ["uninstall", "--prepare", "--yes"] {
            return Err(io::Error::other(
                "Usage: daedalus uninstall --prepare --yes (installer helper)",
            ));
        }
        daedalus_tui::app::windows_install::prepare_uninstall().map_err(io::Error::other)?;
        println!("Telegram shutdown complete. Private configuration is preserved.");
        return Ok(());
    }
    #[cfg(windows)]
    if args.first().is_some_and(|arg| arg == "install") {
        let wait_pid = match args.as_slice() {
            [install, yes] if install == "install" && yes == "--yes" => None,
            [install, yes, wait, pid]
                if install == "install" && yes == "--yes" && wait == "--wait-pid" =>
            {
                Some(
                    pid.parse::<u32>()
                        .map_err(|_| io::Error::other("Invalid parent PID"))?,
                )
            }
            _ => {
                return Err(io::Error::other(
                    "Usage: daedalus install --yes [--wait-pid PID]",
                ));
            }
        };
        let installed = daedalus_tui::app::windows_install::install_current(wait_pid)
            .map_err(io::Error::other)?;
        println!("Installed Daedalus at {}", installed.display());
        return Ok(());
    }
    if args
        .first()
        .is_some_and(|arg| arg == "terminal-native" || arg == "shell")
    {
        let native_args = if args[0] == "shell" {
            args.as_slice()
        } else {
            &args[1..]
        };
        return daedalus_tui::app::native_terminal::cli(native_args).map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "agent") {
        return daedalus_tui::app::agent_tools::run(
            &args[1..],
            io::stdin().lock(),
            &mut io::stdout(),
        )
        .map_err(io::Error::other);
    }
    if args
        .first()
        .is_some_and(|arg| matches!(arg.as_str(), "job" | "jobs" | "jobctl"))
    {
        return daedalus_tui::app::public_cli::run_job(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "tma") {
        return daedalus_tui::app::public_cli::run_attach(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "update") {
        return daedalus_tui::app::update::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "memory") {
        return daedalus_tui::app::memory_status::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "history") {
        return daedalus_tui::app::history::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "dashboard") {
        return daedalus_tui::app::dashboard::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "route") {
        return daedalus_tui::app::route_cli::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "gateway") {
        return daedalus_tui::app::gateway_config::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "gateway-exec") {
        return daedalus_tui::app::gateway::run(&args[1..]).map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "telegram") {
        return daedalus_tui::app::telegram_service::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "diagnostics") {
        return daedalus_tui::app::diagnostics::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "setup")
        && args.iter().skip(1).any(|arg| arg == "--cli")
    {
        let options: Vec<String> = args
            .iter()
            .skip(1)
            .filter(|arg| arg.as_str() != "--cli")
            .cloned()
            .collect();
        return daedalus_tui::app::wizard::run(
            &options,
            &mut io::stdin().lock(),
            &mut io::stdout(),
        )
        .map_err(io::Error::other);
    }
    if args
        .first()
        .is_some_and(|arg| matches!(arg.as_str(), "hook" | "goal"))
    {
        let result = daedalus_tui::app::hook_cli::run(
            &args[0],
            &args[1..],
            io::stdin().lock(),
            &mut io::stdout(),
        );
        if args[0] == "hook"
            && args.get(1).is_some_and(|arg| arg == "run")
            && args
                .windows(2)
                .any(|pair| pair[0] == "--event-kind" && pair[1] == "PreToolUse")
        {
            if let Err(error) = result {
                // Only an explicitly configured tool hook uses exit 2.
                // On Stop, exit 2 would request unwanted continuation.
                eprintln!("{error}");
                std::process::exit(2);
            }
            return Ok(());
        }
        return result.map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "backend") {
        if args == ["backend", "--stdio", "--demo"] {
            return daedalus_tui::app::demo::run(&mut io::stdin().lock(), &mut io::stdout().lock())
                .map_err(io::Error::other);
        }
        if args.len() == 7
            && args[1] == "--stdio"
            && args[2] == "--config-dir"
            && args[4] == "--first-run"
            && args[5] == "--workspace"
        {
            return daedalus_tui::app::backend::run_first_run(
                &mut io::stdin().lock(),
                &mut io::stdout().lock(),
                std::path::Path::new(&args[3]),
                std::path::Path::new(&args[6]),
            )
            .map_err(io::Error::other);
        }
        if args.len() != 4 || args[1] != "--stdio" || args[2] != "--config-dir" {
            return Err(io::Error::other(
                "Usage: daedalus backend --stdio --config-dir ABS | --demo",
            ));
        }
        return daedalus_tui::app::backend::run(
            &mut io::stdin().lock(),
            &mut io::stdout().lock(),
            std::path::Path::new(&args[3]),
        )
        .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "config") {
        return daedalus_tui::app::cli::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args
        .first()
        .is_some_and(|arg| matches!(arg.as_str(), "checkpoint" | "ckpt"))
    {
        return daedalus_tui::app::session_cli::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "workspace-usage") {
        return daedalus_tui::app::workspace_api::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args
        .get(..2)
        .is_some_and(|prefix| prefix == ["armonia", "names"])
    {
        return daedalus_tui::app::armonia_names::run(&args[2..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "inventory") {
        return daedalus_tui::app::inventory::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "agent-identity") {
        return daedalus_tui::app::agent_identity::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.first().is_some_and(|arg| arg == "terminal") {
        return daedalus_tui::app::terminal_cli::run(&args[1..], &mut io::stdout())
            .map_err(io::Error::other);
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("daedalus {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "Daedalus {} terminal control interface\nUsage: daedalus [tui|popup|setup] [--demo] [--config-dir PATH] [--version]\n\nCommands: tui, popup, herdr, pane, api, setup, shell, bash, claude, grok, codex, identity, access, tmux-profile, terminal-native, agent, inventory, workspace-usage, terminal, checkpoint, orchestrate, route, job, hook, goal, telegram, memory, gateway, dashboard, history, config, diagnostics, agent-identity, update.\nUse COMMAND --help for its options.\nRemote: daedalus tui --remote SSH_ALIAS --remote-config-dir /absolute/remote/state [--remote-bin /path/to/daedalus].\nConfigure SSH authentication and the remote instance first; the header identifies its host.\n\nTab or 0-9: sections; Ctrl+P: commands; /: search; ?: key bar; q: exit.\nWorkspaces: F10 Desk, n new workspace, + new tab in Desk, --restore-view starts the previous layout. F2 actions, F11 fullscreen, F4 open in Desk, F5 checkpoint, F6 Git review, F7 agent tasks; [ and ] switch Desk / Tree / Cube; o orders by activity;\na attaches; w watches.\nInside an attached terminal, Ctrl+] then D detaches; the terminal keeps running.\nNO_COLOR=1 removes color; DAEDALUS_REDUCED_MOTION=1 stops animation;\nDAEDALUS_ICONS=ascii uses plain characters; DAEDALUS_BACKDROP=0 hides the background\nlight and artwork; DAEDALUS_SPLASH=0 skips the start-up splash;\nDAEDALUS_GRAPHICS=0 keeps artwork to text cells, =kitty always asks for pictures;\nDAEDALUS_SCREENSAVER=SECONDS sets the idle time before the screensaver (0: never); s toggles it.",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    let remote = daedalus_tui::app::remote::take_options(&mut args).map_err(io::Error::other)?;
    let (mut setup, restore_view, backend_args) = parse_args(args)?;
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other(
            "Interactive terminal required; use daedalus inventory --json for scripts",
        ));
    }
    let launch = daedalus_tui::app::startup::Launch::resolve(
        &backend_args,
        &std::env::current_dir()?,
        |name| std::env::var_os(name),
    )
    .map_err(io::Error::other)?;
    let settings = launch.interface_settings().map_err(io::Error::other)?;
    setup |= launch.first_run && remote.is_none();
    let mut backend = if let Some(remote) = &remote {
        remote.backend().map_err(io::Error::other)?
    } else {
        launch.command(std::env::current_exe()?.as_os_str())
    };
    daedalus_tui::platform::hide_console(&mut backend);
    let mut child = backend
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let mut host = Host { child, input };
    let (tx, rx) = mpsc::sync_channel(daedalus_tui::protocol::QUEUE_CAPACITY);
    thread::spawn(move || {
        let mut reader = BufReader::new(output);
        while let Ok(Some(value)) =
            daedalus_tui::protocol::read_frame(&mut reader, daedalus_tui::protocol::MAX_FRAME_BYTES)
        {
            if tx.send(value).is_err() {
                break;
            }
        }
    });
    let theme = theme::Theme::from_env(&settings);
    let mut ui = Ui {
        snapshot: initial_snapshot(),
        settings: settings.clone(),
        theme,
        still: theme.reduced_motion,
        splash: (theme.splash && !popup).then(Splash::new),
        popup,
        popup_start: popup,
        remote,
        page: if setup { OVERVIEW } else { WORKSPACES },
        busy: true,
        status: "Discovering local configuration…".into(),
        preview_rows: 8,
        ..Ui::default()
    };
    ui.begin_request(false, ui.navigation_revision);
    let mut updater = update_ui::Controller::new(
        !backend_args.iter().any(|arg| arg == "--demo")
            && std::env::var("DAEDALUS_UPDATE_CHECK")
                .ok()
                .or_else(|| settings.environment_default("DAEDALUS_UPDATE_CHECK"))
                .as_deref()
                != Some("0"),
    );
    let mut last = Instant::now();
    let mut suspended = false;
    // An action chosen during a background refresh waits for that refresh.
    let mut queued: Option<PendingRequest> = None;
    // Whether the first inventory has arrived; setup waits for it.
    let mut inventory = false;
    let mut terminal = ratatui::init();
    // Ask about pictures before anything else reads the input. The first
    // frame shows while the terminal answers. Logos also work without a splash.
    if ((theme.backdrop && ui.splash.is_some()) || harness_icons::requested(&ui))
        && graphics::wanted(|name| {
            std::env::var(name)
                .ok()
                .or_else(|| settings.environment_default(name))
        })
    {
        terminal.draw(|f| view::draw(f, &mut ui))?;
        ui.kitty = graphics::probe(Duration::from_millis(settings.graphics_probe_timeout_ms));
        if ui.kitty.is_some() && theme.backdrop && ui.splash.is_some() {
            graphics::transmit(&mut io::stdout())?;
        }
        // The wait for the answer and the picture's upload do not count
        // against the splash; its light starts spreading now.
        if let Some(splash) = ui.splash.as_mut() {
            splash.started = Instant::now();
        }
    }
    execute!(
        io::stdout(),
        EnableMouseCapture,
        EnableBracketedPaste,
        EnableFocusChange
    )?;
    // While this process owns the Herdr pane, right click stays in Daedalus.
    let _herdr_menu = if popup || backend_args.iter().any(|arg| arg == "--demo") {
        None
    } else {
        HerdrMenuGuard::engage()
    };
    let mut dirty = true;
    let mut last_draw = Instant::now();
    let mut focused = true;
    let result = (|| -> io::Result<()> {
        'ui: loop {
            loop {
                match rx.try_recv() {
                    Ok(value) => {
                        dirty = true;
                        if value["version"] != PROTOCOL {
                            return Err(io::Error::other("Unsupported backend protocol"));
                        }
                        match value["kind"].as_str().unwrap_or("") {
                            "state" => {
                                let state: Snapshot =
                                    serde_json::from_value(value).map_err(io::Error::other)?;
                                let start_desk = !inventory
                                    && !restore_view
                                    && !popup
                                    && ui.request_navigation_is_current();
                                let selected =
                                    start_desk.then(|| state.workspace.apply.selected.clone());
                                apply_state(&mut ui, state);
                                if let Some(selected) = selected {
                                    ui.set_view(View::Desk);
                                    if !selected.is_empty() {
                                        ui.reveal(&selected);
                                    }
                                }
                                let automatic = !ui.snapshot.demo
                                    && std::env::var("DAEDALUS_UPDATE_CHECK")
                                        .ok()
                                        .or_else(|| {
                                            ui.settings.environment_default("DAEDALUS_UPDATE_CHECK")
                                        })
                                        .as_deref()
                                        != Some("0");
                                updater.set_automatic(automatic);
                                if let Some(splash) = ui.splash.as_mut() {
                                    splash.ready.get_or_insert_with(Instant::now);
                                }
                                inventory = true;
                                last = Instant::now();
                                if let Some(request) = queued.take() {
                                    request.send(&mut ui, &mut host)?;
                                }
                            }
                            "dialog" => {
                                // A question is never hidden behind the splash
                                // or the screensaver.
                                end_splash(&mut ui);
                                wake(&mut ui);
                                let mut dialog = Dialog::from(value);
                                dialog.opened = Some(Instant::now());
                                ui.dialog = Some(dialog);
                                ui.options = None;
                            }
                            "attach" => open_embed(&mut ui, &value["plan"]),
                            "previews" => {
                                ui.preview_pending = false;
                                if ui.preview_from_desk != (ui.view == View::Desk) {
                                    ui.last_preview = None;
                                    ui.preview_sent.clear();
                                    continue;
                                }
                                for item in value["items"].as_array().into_iter().flatten() {
                                    let field = |k: &str| item[k].as_str().unwrap_or("");
                                    let id = field("id");
                                    if ui.preview_from_desk {
                                        if !ui.preview_targets.iter().any(|node| node == id) {
                                            continue;
                                        }
                                        if item["error"].is_string() {
                                            ui.desk_frames.remove(id);
                                        }
                                    }
                                    desk_observers::sync(&mut ui, id, item);
                                    if !ui.observers.contains_key(id) {
                                        ui.desk_frames.remove(id);
                                    }
                                    ui.previews.insert(
                                        field("id").to_owned(),
                                        Preview::new(field("text"), field("error")),
                                    );
                                }
                            }
                            "external_done" => {
                                ui.harness_logo_cache.invalidate();
                                terminal = ratatui::init();
                                execute!(
                                    io::stdout(),
                                    EnableMouseCapture,
                                    EnableBracketedPaste,
                                    EnableFocusChange
                                )?;
                                suspended = false;
                            }
                            "error" => {
                                ui.busy = false;
                                ui.finish_request();
                                ui.preview_pending = false;
                                ui.status_error = true;
                                ui.status =
                                    value["message"].as_str().unwrap_or("Backend error").into();
                            }
                            _ => {}
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err(io::Error::other(
                            "Backend stopped; no action outcome can be assumed",
                        ));
                    }
                }
            }
            if suspended {
                ui.observers.clear();
                ui.desk_frames.clear();
                thread::sleep(Duration::from_millis(ui.settings.suspended_poll_ms));
                continue;
            }
            if let Some(embed) = ui.embed.as_mut() {
                dirty |= embed.pump();
            }
            dirty |= desk_observers::pump(&mut ui);
            if ui
                .splash
                .as_mut()
                .is_some_and(|s| !s.advance(ui.theme.animated()))
            {
                end_splash(&mut ui);
                dirty = true;
            }
            // Setup, asked for or on a first run, opens a question, and a
            // question ends the splash at once; so it waits for the splash.
            if setup && inventory && setup_due(&ui) && queued.is_none() {
                setup = false;
                PendingRequest::new(&ui, json!({"op":"action","page":OVERVIEW,"action":"setup"}))
                    .send(&mut ui, &mut host)?;
            }
            if std::mem::take(&mut ui.updates_requested) {
                updater.open();
            }
            updater.poll(
                inventory
                    && ui.splash.is_none()
                    && ui.dialog.is_none()
                    && ui.options.is_none()
                    && ui.embed.is_none()
                    && !ui.searching
                    && !ui.busy,
            );
            if updater.should_quit() {
                // The backend remembers the view, then exits.
                if host
                    .send(json!({"op":"quit","view":view_state(&ui)}))
                    .is_ok()
                {
                    host.wait_exit(
                        Duration::from_millis(ui.settings.quit_timeout_ms),
                        Duration::from_millis(ui.settings.quit_poll_ms),
                    );
                }
                break 'ui;
            }
            if updater.visible() {
                wake(&mut ui);
                ui.saver.last_input = Instant::now();
            }
            if !updater.visible()
                && may_rest(&ui)
                && ui.saver.due(ui.theme.screensaver, Instant::now())
            {
                ui.saver.since = Some(Instant::now());
                dirty = true;
            }
            // Input polling and stream draining are independent of painting.
            // Idle clocks need one update per second, even in a live pane.
            if dirty || updater.visible() || needs_frame(&ui, focused, last_draw.elapsed()) {
                // Commit the grid and its graphics together on supporting terminals.
                let sync = cfg!(unix) && ui.page == WORKSPACES && ui.view == View::Desk;
                let mut draw = || -> io::Result<()> {
                    terminal.draw(|f| {
                        view::draw(f, &mut ui);
                        let area = f.area();
                        updater.draw(f, area, &ui.theme);
                        if updater.visible() {
                            ui.harness_logo_targets.get_mut().clear();
                        }
                    })?;
                    show_picture(&mut ui, &mut io::stdout())?;
                    harness_icons::show(&mut ui, &mut io::stdout())?;
                    Ok(())
                };
                if sync {
                    io::stdout().sync_update(|_| draw())??;
                } else {
                    draw()?;
                }
                desk_observers::prune(&mut ui);
                last_draw = Instant::now();
                dirty = false;
            }
            // Drain ready input before repainting. Mouse motion and fast typing
            // must not queue one full rendering interval per event.
            let mut input_started: Option<Instant> = None;
            for batch in 0..ui.settings.input_batch_limit {
                if input_started.is_some_and(|at| {
                    at.elapsed() >= Duration::from_millis(ui.settings.input_batch_ms)
                }) {
                    break;
                }
                if !event::poll(if batch == 0 {
                    frame_interval(&ui)
                } else {
                    Duration::ZERO
                })? {
                    break;
                }
                input_started.get_or_insert_with(Instant::now);
                if let Some(id) = ui.selected_terminal() {
                    ui.last_selected = id;
                }
                let event = event::read()?;
                if !matches!(
                    event,
                    Event::Mouse(MouseEvent {
                        kind: MouseEventKind::Moved,
                        ..
                    })
                ) {
                    ui.attach_click = None;
                }
                dirty = true;
                match event {
                    Event::FocusLost => focused = false,
                    Event::FocusGained | Event::Key(_) | Event::Paste(_) | Event::Mouse(_) => {
                        focused = true
                    }
                    _ => {}
                }
                if ui.splash.is_some() && skips_splash(&event) {
                    end_splash(&mut ui);
                    continue;
                }
                if matches!(event, Event::Resize(..)) {
                    ui.last_preview = None;
                    map::cancel(&mut ui);
                    ui.pane_resize = None;
                    ui.dragging = None;
                    ui.inline_screen = None;
                    if let Some(embed) = ui.embed.as_mut() {
                        embed.origin = None;
                    }
                }
                if matches!(event, Event::Resize(..) | Event::FocusGained) {
                    // The screen is redrawn from scratch; so is the picture. A
                    // multiplexer may blank a pane that lost focus, or repaint it
                    // at the same size, and the diff alone would never refill it.
                    repaint(&mut terminal)?;
                    ui.harness_logo_cache.invalidate();
                    if ui.kitty_shown.take().is_some() {
                        graphics::remove(&mut io::stdout(), false)?;
                    }
                }
                if updater.visible() {
                    match event {
                        Event::Key(key) => {
                            updater.key(key);
                        }
                        Event::Mouse(mouse) => {
                            updater.mouse(mouse);
                        }
                        _ => {}
                    }
                    continue;
                }
                if saver_input(&mut ui, &event) {
                    continue;
                }
                let event = match event {
                    Event::Mouse(mouse) => hotkey_bar::key_for_click(&ui, mouse)
                        .map(Event::Key)
                        .unwrap_or(Event::Mouse(mouse)),
                    other => other,
                };
                let step = match event {
                    Event::Paste(text) => paste(&mut ui, &text),
                    Event::Key(key) if key.kind != KeyEventKind::Release => {
                        let update_shortcut = matches!(key.code, KeyCode::Char('u' | 'U'))
                            && (ui.embed.as_ref().is_some_and(|embed| embed.prefix)
                                || (key.modifiers.contains(KeyModifiers::CONTROL)
                                    && !ui
                                        .embed
                                        .as_ref()
                                        .is_some_and(|embed| embed.mode == Mode::Control)));
                        if shortcuts::key(&mut ui, key) {
                            Step::Continue
                        } else if update_shortcut && ui.dialog.is_none() && ui.options.is_none() {
                            if let Some(embed) = ui.embed.as_mut() {
                                embed.prefix = false;
                            }
                            updater.open();
                            Step::Continue
                        } else if let Some(dialog) = ui.dialog.take() {
                            suspended |= dialog_key(&mut ui, dialog, key, &mut host)?;
                            Step::Continue
                        } else if ui.options.is_some() {
                            options_key(&mut ui, key);
                            Step::Continue
                        } else {
                            key_event(&mut ui, key)
                        }
                    }
                    Event::Mouse(mouse) => {
                        if shortcuts::mouse(&mut ui, mouse) {
                            Step::Continue
                        } else if ui.dialog.is_some() {
                            if mouse.kind == MouseEventKind::Down(event::MouseButton::Left)
                                && ui.binding_search.is_none()
                                && ui
                                    .dialog
                                    .as_ref()
                                    .and_then(|d| d.location_review)
                                    .is_some_and(|r| r.contains((mouse.column, mouse.row).into()))
                                && let Some(dialog) = ui.dialog.take()
                            {
                                suspended |= dialog_key(
                                    &mut ui,
                                    dialog,
                                    KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                                    &mut host,
                                )?;
                            } else {
                                dialog_mouse(&mut ui, mouse);
                            }
                            Step::Continue
                        } else {
                            mouse_event(&mut ui, mouse)
                        }
                    }
                    _ => Step::Continue,
                };
                match step {
                    Step::Quit => {
                        updater.request_exit();
                        break;
                    }
                    Step::Send(_) if ui.action_pending => {
                        ui.status = ACTION_WAIT.into();
                    }
                    Step::Send(request) => {
                        let request = PendingRequest::new(&ui, request);
                        if ui.busy || ui.preview_pending {
                            queued = Some(request);
                        } else {
                            request.send(&mut ui, &mut host)?;
                        }
                    }
                    Step::Continue => {}
                }
            }
            if !ui.busy
                && ui.dialog.is_none()
                && !ui.preview_pending
                && queued.is_none()
                && last.elapsed() > Duration::from_millis(ui.settings.refresh_interval_ms)
            {
                PendingRequest::new(&ui, json!({"op":"refresh"})).send(&mut ui, &mut host)?;
                last = Instant::now();
            }
            // Panel sizes need no answer, so they never wait behind an action.
            if ui.dragging.is_none()
                && ui.map.drag.is_none()
                && ui.dialog.is_none()
                && !ui.busy
                && ui.sizes_changed.is_some_and(|at| {
                    at.elapsed() > Duration::from_millis(ui.settings.resize_debounce_ms)
                })
            {
                ui.sizes_changed = None;
                host.send(json!({"op":"view","view":view_state(&ui)}))?;
            }
            if queued.is_none() && previews_due(&ui) {
                host.send(next_preview_batch(&mut ui))?;
                ui.preview_pending = true;
                ui.last_preview = Some(Instant::now());
            }
            if !ui.busy
                && !ui.preview_pending
                && let Some(request) = queued.take()
            {
                request.send(&mut ui, &mut host)?;
            }
        }
        Ok(())
    })();
    if let Some(mut embed) = ui.embed.take() {
        embed.detach();
    }
    if ui.kitty.is_some() {
        let _ = ui.harness_logo_cache.hide(&mut io::stdout());
        let _ = graphics::remove(&mut io::stdout(), true);
    }
    let _ = execute!(
        io::stdout(),
        DisableFocusChange,
        DisableMouseCapture,
        DisableBracketedPaste
    );
    ratatui::restore();
    drop(_herdr_menu);
    #[cfg(windows)]
    if result.is_ok()
        && let Some(installer) = updater.take_installer()
    {
        std::process::Command::new(installer)
            .arg(format!("/PARENT_PID={}", std::process::id()))
            .spawn()?;
    }
    result
}

/// Bounded preview reads: terminals on screen only (tiles, the Tree's
/// Details panel, or the other terminals of a tab in Focus), while nothing
/// else is pending.
fn next_preview_batch(ui: &mut Ui) -> Value {
    // Keep requests within the backend limit even on very large split tabs.
    // A changed target list invalidates any partially sent batch.
    use daedalus_tui::app::backend::PREVIEW_LIMIT;
    // A Tree preview of the first pane is a complete request. It cannot
    // be treated as the beginning of a later Desk batch for the same tab.
    if ui.preview_sent != ui.preview_targets || ui.preview_from_desk != (ui.view == View::Desk) {
        ui.preview_next = 0;
        ui.preview_sent.clone_from(&ui.preview_targets);
    }
    ui.preview_from_desk = ui.view == View::Desk;
    let start = ui.preview_next;
    let mut end = start;
    let mut nodes = Vec::new();
    for id in &ui.preview_targets[start..] {
        end += 1;
        if desk_observers::needs_capture(ui, id) {
            nodes.push(id);
            if nodes.len() == PREVIEW_LIMIT {
                break;
            }
        }
    }
    let offset = nodes
        .iter()
        .filter_map(|id| ui.preview_offsets.get(*id))
        .copied()
        .max()
        .unwrap_or(0);
    ui.preview_next = if end < ui.preview_targets.len() {
        end
    } else {
        0
    };
    json!({"op":"previews","desk":ui.view == View::Desk,"history":offset>0,"nodes":nodes,"rows":ui.preview_rows.saturating_add(offset).min(200)})
}

fn previews_due(ui: &Ui) -> bool {
    let since = ui.last_preview.map(|t| t.elapsed());
    let changed = ui.preview_next > 0
        || ui.preview_targets != ui.preview_sent
        || ui.preview_from_desk != (ui.view == View::Desk);
    ui.page == WORKSPACES
        && ui.saver.since.is_none()
        && ui.dialog.is_none()
        && !ui.action_pending
        && !ui.busy
        && !ui.preview_pending
        && !desk_observers::settling(ui)
        && ui
            .preview_targets
            .iter()
            .any(|node| desk_observers::needs_capture(ui, node))
        && since.is_none_or(|t| {
            t > Duration::from_millis(ui.settings.preview_interval_ms)
                || (changed && t > Duration::from_millis(ui.settings.preview_settle_ms))
        })
}

/// The Workspaces view to remember, even while another page is open.
fn view_state(ui: &Ui) -> Value {
    let selected = if ui.page != WORKSPACES {
        ui.last_selected.clone()
    } else if ui.view == View::Focus {
        ui.focus_target.clone()
    } else {
        ui.selected_terminal().unwrap_or_default()
    };
    let layout = ui.fullscreen_from.unwrap_or(ui.view);
    json!({
        "mode": if layout == View::Desk {ui.saved_layout.name()} else {layout.name()},
        "selected": selected,
        "sizes": ui.sizes,
        "map": ui.map.cards,
        "map_native": ui.map.native_signatures,
        "map_split": if matches!(ui.map.split.as_str(),"columns"|"rows"){ui.map.split.as_str()}else{"off"},
        "map_primary": ui.map.primary,
        "map_peer": ui.map.peer,
        "map_ratio": if ui.map.ratio<10{50}else{ui.map.ratio.clamp(10,90)},
        "palette": ui.theme.palette.name(),
        "backdrop": ui.look.name(),
        "saver": if ui.saver.enabled { "on" } else { "off" },
        "order": ui.order.name(),
        "details": switch(ui.prefs.details),
        "screen": switch(ui.prefs.screen),
        "pinned": switch(ui.prefs.pinned),
        "recent": switch(ui.prefs.recent),
        "badges": switch(ui.prefs.badges),
        "vitals": switch(ui.prefs.vitals),
        "motion": switch(ui.prefs.motion),
        "keys": switch(!ui.hide_keys),
    })
}

fn switch(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// A Workspaces request about one exact terminal.
fn terminal_request(ui: &Ui, action: &str, node: &str) -> Value {
    let mut request =
        json!({"op":"action","page":WORKSPACES,"action":action,"node":node,"view":view_state(ui)});
    if (matches!(
        action,
        "terminal.fork" | "terminal.quick-fork" | "terminal.handoff"
    ) || action.starts_with("checkpoint.")
        || action == node)
        && let Some(sid) = ui.terminal_node(node).and_then(|n| n.conversation_id())
    {
        request["expected_session"] = json!(sid);
    }
    if node.is_empty()
        && matches!(
            action,
            "project.home-shell" | "project.review" | "workspace.orchestrate"
        )
    {
        request.as_object_mut().unwrap().remove("node");
    }
    request
}

/// Finish a request without replacing navigation started after it was selected.
fn apply_state(ui: &mut Ui, mut state: Snapshot) {
    let action_completed = ui.action_pending;
    let navigation_current = ui.request_navigation_is_current();
    if action_completed && navigation_current && state.page != ui.page {
        ui.navigate(state.page);
    }
    if !navigation_current {
        state.focus.clear();
        state.workspace.apply.mode.clear();
        state.workspace.apply.selected.clear();
        state.workspace.apply.map = None;
        for key in [
            "map_split",
            "map_primary",
            "map_peer",
            "map_ratio",
            "map_native",
        ] {
            state.workspace.apply.switches.remove(key);
        }
    }
    if ui.page != WORKSPACES {
        leave_focus(ui);
    }
    // Creation replies include the saved backend layout. The workspace
    // button belongs to Desk and should only select the new shell.
    let created = ui.opening_workspace
        && navigation_current
        && ui.view == View::Desk
        && !state.workspace.apply.selected.is_empty();
    let target = created.then(|| {
        state.workspace.apply.mode.clear();
        ui.filter.clear();
        ui.searching = false;
        ui.pinned_only = false;
        std::mem::take(&mut state.workspace.apply.selected)
    });
    ui.update(state);
    if let Some(id) = target {
        ui.reveal(&id);
    }
    if ui.popup_start && !ui.snapshot.tree.is_empty() {
        ui.popup_start = false;
        ui.view = View::Desk;
        ui.previous = View::Desk;
        let pane = std::env::var("HERDR_ACTIVE_PANE_ID").unwrap_or_default();
        let session = std::env::var("HERDR_SESSION").unwrap_or_default();
        let matching: Vec<_> = ui
            .snapshot
            .tree
            .iter()
            .filter(|n| {
                let key: Vec<Value> = serde_json::from_str(&n.id).unwrap_or_default();
                n.tile.is_some()
                    && key.len() >= 3
                    && key[0] == "herdr"
                    && (session.is_empty() || key[1] == session)
                    && key[key.len() - 2] == pane
            })
            .map(|n| n.id.clone())
            .collect();
        if matching.len() == 1 {
            ui.reveal(&matching[0]);
        }
    }
    ui.busy = false;
    ui.finish_request();
    ui.refresh_status(action_completed);
}

fn open_embed(ui: &mut Ui, plan: &Value) {
    let click = ui
        .attach_click
        .take()
        .filter(|_| ui.request_navigation_is_current());
    // An attach frame completes the backend action without a following state
    // frame. Stream connection progress belongs to Embed, not the action lock.
    // Release even on malformed plans or failed process startup so retry works.
    ui.busy = false;
    ui.finish_request();
    let Ok(mut plan) = serde_json::from_value::<Plan>(plan.clone()) else {
        ui.status = "Unexpected attach plan".into();
        ui.status_error = true;
        return;
    };
    // The trusted client connection owns this route, never a backend-provided
    // host or a previous environment's local executable path.
    plan.remote = ui.remote.clone();
    ui.release_input();
    ui.inline_screen = None;
    let (cols, rows) = crossterm::terminal::size().unwrap_or((120, 40));
    // The optional agent identity strip is outside the terminal viewport.
    let (rows, cols) = if ui.zoomed && ui.view == View::Focus {
        let identity = ui.settings.agent_session_ids
            && ui
                .terminal_node(&plan.node)
                .and_then(view::agent_session_label)
                .is_some();
        (rows.saturating_sub(u16::from(identity)).max(2), cols)
    } else {
        view::focus_size(cols, rows)
    };
    let node = plan.node.clone();
    let control = plan.mode == "control";
    let (rows, cols) = if ui.view == View::Desk {
        ui.desk_sizes.get(&node).copied().unwrap_or((rows, cols))
    } else {
        (rows, cols)
    };
    ui.desk_frames.remove(&node);
    let stream = match ui.observers.remove(&node) {
        Some(mut observer) if observer.plan.node == node => {
            if observer.activate_preview(&plan) {
                if let Some(click) = click {
                    click.deliver(ui, &mut observer);
                }
                Ok(observer)
            } else {
                drop(observer);
                Embed::start(plan, rows, cols)
            }
        }
        _ => Embed::start(plan, rows, cols),
    };
    match stream {
        Ok(embed) => {
            // The foreground stream replaces the history capture. Never put
            // the old offset back when input moves to a neighboring pane.
            if ui.view == View::Desk && ui.preview_offsets.remove(&node).is_some() {
                ui.previews.remove(&node);
            }
            ui.page = WORKSPACES;
            if ui.view != View::Focus {
                if !ui.view.grid() {
                    ui.set_view(View::Desk);
                }
                ui.reveal(&node);
            }
            ui.paged_at = Some(Instant::now());
            if !node.is_empty() {
                ui.focus_target = node;
            }
            ui.embed = Some(embed);
            ui.status = if control {
                "Attaching: keys go to the terminal once it is verified."
            } else {
                "Watching: nothing you type reaches it."
            }
            .into();
            ui.status_error = false;
        }
        Err(error) => {
            ui.status = format!("Could not open the terminal stream: {error}");
            ui.status_error = true;
        }
    }
}

/// Forget what the screen holds and draw every cell again. `Terminal::clear`
/// asks the terminal where the cursor is, which can fail or stall; resizing to
/// the current size clears without asking.
fn repaint(terminal: &mut ratatui::DefaultTerminal) -> io::Result<()> {
    let size = terminal.size()?;
    terminal.resize(ratatui::layout::Rect::new(0, 0, size.width, size.height))
}

/// Leave Focus: only the stream client stops; the terminal keeps running.
fn close_focus(ui: &mut Ui) {
    ui.pane_resize = None;
    ui.fullscreen_from = None;
    ui.zoomed = false;
    if ui.embed.is_some() {
        ui.release_input();
        ui.status = "Detached. The terminal keeps running.".into();
        ui.status_error = false;
    }
    if ui.view == View::Focus {
        ui.view = if ui.previous == View::Focus {
            View::Desk
        } else {
            ui.previous
        };
    }
    ui.inline_screen = None;
    ui.paged_at = Some(Instant::now());
    ui.takeover_armed = false;
    ui.last_preview = None;
    let target = ui.focus_target.clone();
    if !target.is_empty() {
        ui.reveal(&target);
    }
}

/// Leaving Workspaces stops a live view; nothing streams in the background.
/// Stable page shortcut shown beside each entry: 1 starts, 0 opens Help.
fn digit_page(c: char) -> usize {
    (c as usize - '0' as usize + 9) % 10
}

fn leave_focus(ui: &mut Ui) {
    if ui.view == View::Focus || ui.embed.is_some() {
        close_focus(ui);
    }
}

fn paste(ui: &mut Ui, text: &str) -> Step {
    if let Some(query) = ui.binding_search.as_mut() {
        ui_text::append_query(query, text, ui.settings.shortcut_query_limit_chars as usize);
        ui.binding_scroll = 0;
        ui.binding_notice = None;
        return Step::Continue;
    }

    // A form owns paste even when a controlled terminal remains behind it.
    if let Some(dialog) = ui.dialog.as_mut() {
        if dialog.mode == "input" {
            dialog.insert_text(text);
        }
        return Step::Continue;
    }
    if ui.dialog.is_none()
        && ui.options.is_none()
        && ui.page == WORKSPACES
        && ui.inline_screen.is_some()
        && let Some(embed) = ui.embed.as_mut()
        && embed.mode == Mode::Control
        && embed.live()
    {
        let text: String = text.chars().take(1 << 20).collect();
        ui.selection = None;
        ui.selection_history = None;
        ui.text_drag = None;
        ui.selection_copied = false;
        embed.paste(&text);
        return Step::Continue;
    }
    if ui.embed.as_ref().is_some_and(|e| e.mode == Mode::Control) {
        ui.status = "Paste paused until the selected terminal is visible and connected.".into();
        return Step::Continue;
    }
    if ui.searching {
        ui_text::append_query(
            &mut ui.filter,
            text,
            ui.settings.search_query_limit_chars as usize,
        );
        ui.select(0, true);
        ui.select_tile(0);
    }
    Step::Continue
}

/// Returns true when a native program now owns the real terminal.
fn dialog_key(ui: &mut Ui, mut dialog: Dialog, key: KeyEvent, host: &mut Host) -> io::Result<bool> {
    #[cfg(windows)]
    if dialog.mode == "input" && clipboard::paste_key(key) {
        match clipboard::read(ui.settings.clipboard_read_limit_bytes as usize) {
            Ok(text) => dialog.insert_text(&text),
            Err(message) => dialog.description = message.into(),
        }
        ui.dialog = Some(dialog);
        return Ok(false);
    }
    let mut reply = None;
    match key.code {
        KeyCode::Up | KeyCode::Down if !dialog.locations.is_empty() => {
            dialog.move_location(if key.code == KeyCode::Up { -1 } else { 1 });
        }
        KeyCode::Left | KeyCode::Right | KeyCode::Tab if !dialog.locations.is_empty() => {
            if let Some((_, n, _)) = dialog.location(dialog.selected) {
                let choices: Vec<_> = ["below", "right", "window"]
                    .iter()
                    .filter_map(|dir| dialog.location_index(n, dir))
                    .collect();
                if let Some(i) = choices.iter().position(|&i| i == dialog.selected) {
                    let step = if key.code == KeyCode::Left {
                        choices.len() - 1
                    } else {
                        1
                    };
                    dialog.selected = choices[(i + step) % choices.len()];
                }
            }
        }
        KeyCode::Esc => reply = Some(Value::Null),
        KeyCode::Enter => {
            reply = Some(match dialog.mode.as_str() {
                "choose" => dialog
                    .options
                    .get(dialog.selected)
                    .map(|o| json!(o.0))
                    .unwrap_or(Value::Null),
                "input" => json!(dialog.input),
                "external" => json!("ready"),
                _ => json!("close"),
            })
        }
        KeyCode::Up => {
            dialog.selected = dialog.selected.saturating_sub(1);
            if dialog.mode != "choose" {
                dialog.scroll = dialog.scroll.saturating_sub(1);
            }
            dialog.moved = Some(Instant::now());
        }
        KeyCode::Down => {
            dialog.selected = (dialog.selected + 1).min(dialog.options.len().saturating_sub(1));
            if dialog.mode != "choose" {
                dialog.scroll = dialog.scroll.saturating_add(1);
            }
            dialog.moved = Some(Instant::now());
        }
        KeyCode::PageDown => {
            dialog.scroll = dialog
                .scroll
                .saturating_add(ui.settings.list_page_rows as usize)
        }
        KeyCode::PageUp => {
            dialog.scroll = dialog
                .scroll
                .saturating_sub(ui.settings.list_page_rows as usize)
        }
        KeyCode::Home if dialog.mode == "choose" => {
            dialog.selected = 0;
            dialog.moved = Some(Instant::now());
        }
        KeyCode::End if dialog.mode == "choose" => {
            dialog.selected = dialog.options.len().saturating_sub(1);
            dialog.moved = Some(Instant::now());
        }
        KeyCode::Home if dialog.mode != "input" => dialog.scroll = 0,
        KeyCode::End if dialog.mode != "input" => dialog.scroll = usize::MAX,
        KeyCode::Backspace if dialog.mode == "input" => {
            dialog.erase_input(true);
        }
        KeyCode::Char('u')
            if dialog.mode == "input" && key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            dialog.input.clear();
            dialog.input_cursor = Some(0);
        }
        KeyCode::Delete if dialog.mode == "input" => dialog.erase_input(false),
        KeyCode::Left if dialog.mode == "input" => dialog.move_cursor(false),
        KeyCode::Right if dialog.mode == "input" => dialog.move_cursor(true),
        KeyCode::Home if dialog.mode == "input" => dialog.input_cursor = Some(0),
        KeyCode::End if dialog.mode == "input" => dialog.input_cursor = Some(dialog.input.len()),
        KeyCode::Char(c)
            if dialog.mode == "input"
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            dialog.insert_text(&c.to_string());
        }
        _ => {}
    }
    let Some(value) = reply else {
        ui.dialog = Some(dialog);
        return Ok(false);
    };
    let external = dialog.mode == "external" && value == "ready";
    if external && ui.remote.is_some() {
        host.send(json!({"op":"reply","id":dialog.id,"value":null}))?;
        ui.status =
            "Remote native viewers require a remote TTY. Use Attach or Watch inside Daedalus."
                .into();
        ui.status_error = true;
        return Ok(false);
    }
    if external {
        // The native client takes the real terminal; stop the embedded view first.
        leave_focus(ui);
        ui.harness_logo_cache.hide(&mut io::stdout())?;
        execute!(
            io::stdout(),
            DisableFocusChange,
            DisableMouseCapture,
            DisableBracketedPaste
        )?;
        ratatui::restore();
    }
    host.send(json!({"op":"reply","id":dialog.id,"value":value}))?;
    Ok(external)
}

/// A modal owns mouse input; choosing a row never confirms an action.
fn dialog_mouse(ui: &mut Ui, mouse: MouseEvent) {
    if ui.binding_search.is_some() {
        return;
    }
    let Some(dialog) = ui.dialog.as_mut() else {
        return;
    };
    match mouse.kind {
        MouseEventKind::Down(event::MouseButton::Left) if dialog.mode == "choose" => {
            let at = ratatui::layout::Position::new(mouse.column, mouse.row);
            if let Some((_, selected)) = ui.dialog_hits.iter().find(|(rect, _)| rect.contains(at)) {
                dialog.selected = *selected;
                dialog.moved = Some(Instant::now());
            }
        }
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp if !dialog.locations.is_empty() => {
            dialog.move_location(if mouse.kind == MouseEventKind::ScrollDown {
                1
            } else {
                -1
            });
        }
        MouseEventKind::ScrollDown if dialog.mode == "choose" => {
            dialog.selected = dialog
                .selected
                .saturating_add(ui.settings.choice_wheel_items as usize)
                .min(dialog.options.len().saturating_sub(1));
            dialog.moved = Some(Instant::now());
        }
        MouseEventKind::ScrollUp if dialog.mode == "choose" => {
            dialog.selected = dialog
                .selected
                .saturating_sub(ui.settings.choice_wheel_items as usize);
            dialog.moved = Some(Instant::now());
        }
        MouseEventKind::ScrollDown if dialog.mode != "input" => {
            dialog.scroll = dialog
                .scroll
                .saturating_add(ui.settings.mouse_scroll_rows as usize)
        }
        MouseEventKind::ScrollUp if dialog.mode != "input" => {
            dialog.scroll = dialog
                .scroll
                .saturating_sub(ui.settings.mouse_scroll_rows as usize)
        }
        _ => {}
    }
}

/// The key after Ctrl+] while a terminal is open in Focus.
fn prefix_command(ui: &mut Ui, key: KeyEvent) -> Step {
    let armed = std::mem::take(&mut ui.takeover_armed);
    match ui.embed.as_mut() {
        Some(embed) => embed.prefix = false,
        None => return Step::Continue,
    }
    if matches!(key.code, KeyCode::Char('[' | ']')) {
        return workspace_key(ui, key).unwrap_or(Step::Continue);
    }
    if ui.view == View::Cube && matches!(key.code, KeyCode::Char('<' | '>' | '+' | '-' | '_' | '='))
    {
        resize_key(ui, key);
        return Step::Continue;
    }
    if ui.view.grid() {
        if matches!(
            key.code,
            KeyCode::Left
                | KeyCode::Right
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Home
                | KeyCode::End
                | KeyCode::Char('[' | ']')
        ) {
            ui.detach_inline();
            return workspace_key(ui, key).unwrap_or(Step::Continue);
        }
        if matches!(key.code, KeyCode::Char('z' | 'Z')) {
            return toggle_fullscreen(ui);
        }
    }
    if let Some(step) = focus_resize_key(ui, key) {
        return step;
    }
    if matches!(key.code, KeyCode::Char('s' | 'S')) {
        return quick_action(ui, "checkpoint.quick");
    }
    if matches!(key.code, KeyCode::Char('n' | 'N')) {
        return quick_action(ui, "terminal.new");
    }
    if matches!(key.code, KeyCode::Char('k' | 'K')) {
        return open_switcher(ui);
    }
    if matches!(key.code, KeyCode::Char('g' | 'G')) {
        return quick_action(ui, "telegram.route");
    }
    if matches!(key.code, KeyCode::Char('w' | 'W' | 'b' | 'B')) {
        return wall_preset(
            ui,
            if matches!(key.code, KeyCode::Char('b' | 'B')) {
                "wall.working"
            } else {
                "wall.all"
            },
        );
    }
    match key.code {
        KeyCode::Char('d' | 'D' | 'q' | 'Q') | KeyCode::Esc => {
            close_focus(ui);
            return Step::Continue;
        }
        KeyCode::Char('m' | 'M') => {
            return match ui.selected_terminal() {
                Some(node) => Step::Send(terminal_request(ui, &node, &node)),
                None => Step::Continue,
            };
        }
        _ => {}
    }
    match key.code {
        KeyCode::Char('z' | 'Z') => {
            toggle_zoom(ui);
            return Step::Continue;
        }
        KeyCode::Left => return move_pane(ui, -1, 0),
        KeyCode::Right => return move_pane(ui, 1, 0),
        KeyCode::Up => return move_pane(ui, 0, -1),
        KeyCode::Down => return move_pane(ui, 0, 1),
        _ => {}
    }
    let Some(embed) = ui.embed.as_mut() else {
        return Step::Continue;
    };
    match key.code {
        KeyCode::Char('o' | 'O') => embed.observe(),
        KeyCode::Char('a' | 'A' | 'c' | 'C') => embed.request_control(),
        KeyCode::Char('r' | 'R') => embed.resync(),
        KeyCode::Char('f' | 'F') => {
            let fit = !embed.fit;
            embed.set_fit(fit);
        }
        KeyCode::Char('t' | 'T') if !embed.is_tmux() => {
            if armed {
                embed.takeover();
            } else {
                ui.takeover_armed = true;
                embed.notice =
                    "Take Herdr's attach slot from its current holder? Ctrl+] then T again confirms."
                        .into();
            }
        }
        // Ctrl+] twice sends one Ctrl+] to the terminal.
        _ if embed::is_prefix(&key) => embed.send(&[0x1d]),
        _ => {}
    }
    Step::Continue
}

fn key_event(ui: &mut Ui, key: KeyEvent) -> Step {
    // A habitual Ctrl+C immediately after a mouse copy must neither exit
    // the UI nor interrupt the running application or copy a newer frame.
    if ui.context.is_none()
        && std::mem::take(&mut ui.selection_copied)
        && ui.selection.take().is_some()
        && clipboard::copy_key(key)
    {
        return Step::Continue;
    }
    if ui.popup && key.code == KeyCode::F(12) {
        return Step::Quit;
    }
    if key.code == KeyCode::Esc && map::cancel(ui) {
        return Step::Continue;
    }
    if let Some(step) = context_menu::key(ui, key) {
        return step;
    }
    if ui.page == WORKSPACES
        && ui.dialog.is_none()
        && ui.options.is_none()
        && ui.binding_search.is_none()
        && (key.code == KeyCode::Menu
            || key.code == KeyCode::F(10) && key.modifiers.contains(KeyModifiers::SHIFT))
    {
        context_menu::open_selected(ui);
        return Step::Continue;
    }
    if ui.page == WORKSPACES
        && ui.view == View::Tree
        && key.code == KeyCode::Enter
        && key.modifiers.contains(KeyModifiers::CONTROL)
    {
        return open_selected_desk(ui);
    }
    // Function keys are reserved by Daedalus in every view, including attached input.
    if ui.dialog.is_none() && ui.options.is_none() && ui.binding_search.is_none() && !ui.searching {
        match key.code {
            KeyCode::F(2) => {
                context_menu::open_selected(ui);
                return Step::Continue;
            }
            KeyCode::F(3) if ui.page == WORKSPACES => return toggle_fullscreen(ui),
            KeyCode::F(4) => {
                if ui.page != WORKSPACES {
                    let selected = ui.last_selected.clone();
                    ui.navigate(WORKSPACES);
                    if !selected.is_empty() {
                        ui.reveal(&selected);
                    }
                }
                return open_selected_desk(ui);
            }
            KeyCode::F(10) => {
                if ui.page != WORKSPACES {
                    ui.navigate(WORKSPACES);
                }
                return switch_view(ui, View::Desk);
            }
            KeyCode::F(5) => return quick_action(ui, "checkpoint.quick"),
            KeyCode::F(6) => {
                return Step::Send(terminal_request(
                    ui,
                    "project.review",
                    &ui.selected_terminal().unwrap_or_default(),
                ));
            }
            KeyCode::F(7) => {
                return Step::Send(terminal_request(
                    ui,
                    "workspace.orchestrate",
                    &ui.selected_terminal().unwrap_or_default(),
                ));
            }
            _ => {}
        }
    }

    if shortcuts::key(ui, key) {
        return Step::Continue;
    }
    if clipboard::copy_key(key) && select::copy(ui) {
        return Step::Continue;
    }

    if key.code == KeyCode::F(11) && ui.page == WORKSPACES {
        if let Some(embed) = ui.embed.as_mut() {
            embed.prefix = false;
        }
        return toggle_fullscreen(ui);
    }
    if ui.pane_resize.is_some() && key.code == KeyCode::Esc {
        ui.pane_resize = None;
        ui.status = "Pane resize cancelled".into();
        return Step::Continue;
    }
    // A hidden grid terminal cannot consume navigation. Keep text blocked, but
    // allow the user to select another face, enlarge it or leave input mode.
    if ui.page == WORKSPACES
        && ui.view.grid()
        && ui.inline_screen.is_none()
        && ui
            .embed
            .as_ref()
            .is_some_and(|e| e.mode == Mode::Control && !e.prefix)
    {
        if key.code == KeyCode::Esc {
            close_focus(ui);
            return Step::Continue;
        }
        if key.code == KeyCode::Char('k') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return open_switcher(ui);
        }
        if !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER)
            && (matches!(
                key.code,
                KeyCode::Left
                    | KeyCode::Right
                    | KeyCode::Up
                    | KeyCode::Down
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::Home
                    | KeyCode::End
                    | KeyCode::Char('[' | ']')
            ) || (ui.view == View::Cube
                && matches!(key.code, KeyCode::Char('<' | '>' | '+' | '-' | '_' | '='))))
        {
            return prefix_command(ui, key);
        }
    }
    // A visible attached terminal gets every key except the Ctrl+] prefix.
    if ui.page == WORKSPACES
        && let Some(embed) = ui.embed.as_mut()
    {
        if embed.prefix {
            return prefix_command(ui, key);
        }
        if embed::is_prefix(&key) {
            embed.prefix = true;
            return Step::Continue;
        }
        if embed.mode == Mode::Control {
            if embed.live() && ui.inline_screen.is_some() {
                #[cfg(windows)]
                if clipboard::paste_key(key) {
                    match clipboard::read(ui.settings.clipboard_read_limit_bytes as usize) {
                        Ok(text) => {
                            embed.paste(&text);
                            ui.status = "Pasted".into();
                            ui.status_error = false;
                        }
                        Err(message) => {
                            ui.status = message.into();
                            ui.status_error = true;
                        }
                    }
                    return Step::Continue;
                }
                embed.key(key);
            } else {
                ui.status = "Input paused until the selected terminal is visible and connected. Ctrl+] then D detaches.".into();
            }
            return Step::Continue;
        }
    }
    if matches!(
        key.code,
        KeyCode::Up
            | KeyCode::Down
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::Esc
            | KeyCode::Char('/')
    ) {
        ui.note_navigation();
    }
    if key.code == KeyCode::Char('k') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return open_switcher(ui);
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        match key.code {
            KeyCode::Char('c') => return Step::Quit,
            KeyCode::Char('p') => {
                leave_focus(ui);
                ui.navigate(COMMANDS);
                ui.searching = true;
                return Step::Continue;
            }
            _ => {}
        }
    }
    if key.code == KeyCode::Enter && ui.action_pending {
        ui.status = ACTION_WAIT.into();
        ui.status_error = false;
        return Step::Continue;
    }
    if ui.switching {
        if key.code == KeyCode::Esc {
            ui.switching = false;
            ui.searching = false;
            ui.filter.clear();
            ui.select(0, true);
            return Step::Continue;
        }
        if key.code == KeyCode::Enter {
            return choose_switcher(ui, None);
        }
        if key.modifiers.contains(KeyModifiers::ALT)
            && let KeyCode::Char(c @ '1'..='9') = key.code
        {
            return choose_switcher(ui, Some((c as usize) - ('1' as usize)));
        }
    }
    let tiles = ui.page == WORKSPACES && ui.view.grid();
    if ui.detail_view.area.is_some() && key.modifiers.contains(KeyModifiers::ALT) {
        match key.code {
            KeyCode::PageUp => {
                ui.detail_view
                    .scroll_by(-(ui.settings.details_page_rows as isize));
                return Step::Continue;
            }
            KeyCode::PageDown => {
                ui.detail_view
                    .scroll_by(ui.settings.details_page_rows as isize);
                return Step::Continue;
            }
            _ => {}
        }
    }
    if ui.searching {
        let row = ui.tile_columns.max(1) as isize;
        match key.code {
            KeyCode::Enter => ui.searching = false,
            KeyCode::Esc => {
                ui.searching = false;
                ui.filter.clear();
                ui.select(0, true);
                ui.select_tile(0);
            }
            KeyCode::Up if tiles => ui.move_tile(-row),
            KeyCode::Down if tiles => ui.move_tile(row),
            KeyCode::Up => ui.move_by(-1),
            KeyCode::Down => ui.move_by(1),
            KeyCode::PageUp if tiles => ui.move_tile(-(ui.settings.list_page_rows as isize)),
            KeyCode::PageDown if tiles => ui.move_tile(ui.settings.list_page_rows as isize),
            KeyCode::Home if tiles => ui.select_tile(0),
            KeyCode::End if tiles => ui.select_tile(usize::MAX),
            KeyCode::PageUp => ui.move_by(-(ui.settings.list_page_rows as isize)),
            KeyCode::PageDown => ui.move_by(ui.settings.list_page_rows as isize),
            KeyCode::Home => ui.select(0, true),
            KeyCode::End => ui.select(usize::MAX, false),
            KeyCode::Backspace => {
                ui_text::backspace(&mut ui.filter);
                ui.select(0, true);
                ui.select_tile(0);
            }
            KeyCode::Char(c)
                if !key.modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) =>
            {
                ui_text::append_query(
                    &mut ui.filter,
                    &c.to_string(),
                    ui.settings.search_query_limit_chars as usize,
                );
                ui.select(0, true);
                ui.select_tile(0);
            }
            _ => {}
        }
        return Step::Continue;
    }
    if ui.page == WORKSPACES && !key.modifiers.contains(KeyModifiers::CONTROL) {
        if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::ALT {
            return switch_view(ui, View::Cube);
        }
        if key.code == KeyCode::Char('W') {
            return wall_preset(ui, "wall.all");
        }
        if key.code == KeyCode::Char('B') {
            return wall_preset(ui, "wall.working");
        }
    }
    if ui.page == WORKSPACES && ui.view == View::Desk && key.modifiers == KeyModifiers::ALT {
        match key.code {
            KeyCode::Left | KeyCode::Right => {
                ui.rail.right = key.code == KeyCode::Right;
                return Step::Continue;
            }
            KeyCode::Char(d @ '1'..='9') => {
                view::desk::jump(ui, d as usize - '0' as usize);
                return Step::Continue;
            }
            _ => {}
        }
    }
    let pages = ui.page_count();
    let workspaces = ui.page == WORKSPACES;
    match key.code {
        KeyCode::Char('q') => return Step::Quit,
        KeyCode::Char('?') => {
            change_option(ui, Item::Keys, true);
            return Step::Continue;
        }
        KeyCode::Char(',') if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT => {
            open_options(ui);
            return Step::Continue;
        }
        KeyCode::Char('/') if ui.view != View::Focus || !workspaces => {
            ui.searching = true;
            return Step::Continue;
        }
        KeyCode::Esc if workspaces && (ui.view == View::Focus || ui.embed.is_some()) => {
            close_focus(ui);
            return Step::Continue;
        }
        KeyCode::Esc
            if workspaces && matches!(ui.view, View::Desk | View::Map) && ui.filter.is_empty() =>
        {
            return switch_view(ui, View::Tree);
        }
        KeyCode::Esc => {
            ui.filter.clear();
            ui.select(0, true);
            ui.select_tile(ui.tile);
            return Step::Continue;
        }
        KeyCode::Tab => {
            leave_focus(ui);
            ui.navigate(ui.adjacent_page(true));
            return Step::Continue;
        }
        KeyCode::BackTab => {
            leave_focus(ui);
            ui.navigate(ui.adjacent_page(false));
            return Step::Continue;
        }
        // Number keys follow the sidebar; 0 is the tenth page.
        KeyCode::Char(c @ '0'..='9') if digit_page(c) < pages.min(COMMANDS) => {
            leave_focus(ui);
            ui.navigate(digit_page(c));
            return Step::Continue;
        }
        KeyCode::Char('r') if !ui.busy => return Step::Send(json!({"op":"refresh"})),
        _ => {}
    }
    if let Some(step) = focus_resize_key(ui, key) {
        return step;
    }
    if resize_key(ui, key) {
        return Step::Continue;
    }
    if workspaces && let Some(step) = workspace_key(ui, key) {
        return step;
    }
    match key.code {
        KeyCode::Up => ui.move_by(-1),
        KeyCode::Down => ui.move_by(1),
        KeyCode::PageUp => ui.move_by(-(ui.settings.list_page_rows as isize)),
        KeyCode::PageDown => ui.move_by(ui.settings.list_page_rows as isize),
        KeyCode::Home => ui.select(0, true),
        KeyCode::End => ui.select(usize::MAX, false),
        KeyCode::Right | KeyCode::Left if workspaces => fold(ui, key.code == KeyCode::Right),
        KeyCode::Char('E') if workspaces => ui.collapsed.clear(),
        KeyCode::Char('C') if workspaces => {
            ui.collapsed = ui
                .snapshot
                .tree
                .iter()
                .filter(|n| n.children)
                .map(|n| n.id.clone())
                .collect();
            ui.select(0, true);
        }
        KeyCode::Enter if !ui.action_pending => {
            if let Some(request) = activate(ui) {
                return Step::Send(request);
            }
        }
        _ => {}
    }
    Step::Continue
}

/// Keys shared by Tree, Tiles and Focus. None falls through to list keys.
/// Cube navigation never forwards input to the harness.
fn cube_key(ui: &mut Ui, key: KeyEvent) -> Option<Step> {
    let delta = match key.code {
        KeyCode::Left | KeyCode::Up | KeyCode::PageUp | KeyCode::Home => -1,
        KeyCode::Right | KeyCode::Down | KeyCode::PageDown | KeyCode::End => 1,
        _ => return None,
    };
    if key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER)
    {
        return None;
    }
    let tiles = ui.tiles();
    let groups = view::cube_groups(ui, &tiles);
    let Some(group_index) = groups.iter().position(|g| g.contains(&ui.tile)) else {
        return Some(Step::Continue);
    };
    let current_key = view::cube_workspace(ui, &tiles[ui.tile]).0;
    let workspace_keys: Vec<_> = groups
        .iter()
        .map(|g| view::cube_workspace(ui, &tiles[g[0]]).0)
        .collect();
    ui.cube_positions
        .retain(|identity, _| workspace_keys.contains(identity));
    ui.cube_positions.insert(
        current_key,
        (tiles[ui.tile].id.clone(), ui.cube_anchor.clone()),
    );
    ui.cube_motion = match key.code {
        KeyCode::Left | KeyCode::Right => (delta as i16, 0),
        _ => (0, delta as i16),
    };
    ui.clicked = None;
    if matches!(key.code, KeyCode::Home | KeyCode::End) {
        let members = &groups[group_index];
        ui.cube_anchor = None;
        ui.select_tile(if key.code == KeyCode::Home {
            members[0]
        } else {
            members[members.len() - 1]
        });
        return Some(Step::Continue);
    }
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    if (alt && matches!(key.code, KeyCode::Up | KeyCode::Down))
        || matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
    {
        let next = (group_index as isize + delta).rem_euclid(groups.len() as isize) as usize;
        let members = &groups[next];
        let key = &workspace_keys[next];
        let remembered = ui.cube_positions.get(key).cloned();
        let selected = remembered
            .as_ref()
            .and_then(|(id, _)| members.iter().find(|i| tiles[**i].id == *id))
            .copied()
            .unwrap_or(members[0]);
        ui.cube_anchor = remembered
            .and_then(|(_, anchor)| anchor)
            .filter(|id| members.iter().any(|i| tiles[*i].id == *id));
        ui.select_tile(selected);
        ui.status = format!(
            "Cube {} of {} · returned to your last terminal",
            next + 1,
            groups.len()
        );
    } else {
        let members = &groups[group_index];
        if alt {
            if ui.cube_anchor.is_none() {
                ui.cube_anchor = Some(tiles[ui.tile].id.clone());
            }
        } else if let Some(anchor) = ui.cube_anchor.take()
            && let Some(index) = members.iter().find(|i| tiles[**i].id == anchor)
        {
            ui.tile = *index;
        }
        let position = members.iter().position(|i| *i == ui.tile).unwrap_or(0);
        let step = if !alt && matches!(key.code, KeyCode::Up | KeyCode::Down) {
            delta * 2
        } else {
            delta
        };
        let next = (position as isize + step).rem_euclid(members.len() as isize) as usize;
        ui.select_tile(members[next]);
        ui.status = if alt {
            "Front terminal changed; cube orientation held."
        } else {
            "Rotated within this workspace."
        }
        .into();
    }
    Some(Step::Continue)
}

fn herdr_right_click(target: &str) -> bool {
    let Ok(pane) = std::env::var("HERDR_PANE_ID") else {
        return false;
    };
    let Ok(session) = std::env::var("HERDR_SESSION") else {
        return false;
    };
    if pane.is_empty()
        || session.is_empty()
        || pane.chars().any(char::is_control)
        || session.chars().any(char::is_control)
        || !matches!(target, "pane" | "herdr")
    {
        return false;
    }
    let program = std::env::var("HERDR_BIN_PATH").unwrap_or_else(|_| "herdr".into());
    std::process::Command::new(program)
        .args([
            "--session",
            &session,
            "pane",
            "input",
            &pane,
            "--right-click",
            target,
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}
struct HerdrMenuGuard;
impl HerdrMenuGuard {
    fn engage() -> Option<Self> {
        herdr_right_click("pane").then_some(Self)
    }
}
impl Drop for HerdrMenuGuard {
    fn drop(&mut self) {
        let _ = herdr_right_click("herdr");
    }
}
fn workspace_key(ui: &mut Ui, key: KeyEvent) -> Option<Step> {
    if let Some(step) = map::key(ui, key) {
        return Some(step);
    }
    let plain = !key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    match key.code {
        KeyCode::Char('n') if plain => {
            return Some(Step::Send(
                json!({"op":"action","page":WORKSPACES,"action":"project.new"}),
            ));
        }
        KeyCode::Char('[' | ']') if plain => {
            let target = match (ui.view, key.code) {
                (View::Tree, KeyCode::Char(']')) | (View::Cube, KeyCode::Char('[')) => View::Desk,
                (View::Desk, KeyCode::Char('[')) | (View::Cube, KeyCode::Char(']')) => View::Tree,
                (View::Tree, _) | (View::Desk, _) => View::Cube,
                _ => View::Desk,
            };
            return Some(switch_view(ui, target));
        }
        KeyCode::Char('z') if plain => return Some(toggle_fullscreen(ui)),
        KeyCode::Char('P') if ui.view.grid() => {
            ui.working_only = false;
            ui.pinned_only = !ui.pinned_only;
            ui.select_tile(0);
            ui.last_preview = None;
            return Some(Step::Continue);
        }
        KeyCode::Char('N') if plain => {
            return Some(quick_action(ui, "terminal.new"));
        }
        KeyCode::Char('L') if plain => {
            // Save from any view, so the layout records Tiles or Focus too.
            return Some(Step::Send(json!({
                "op":"action","page":WORKSPACES,"action":"layout.save","view":view_state(ui),
            })));
        }
        KeyCode::Char('m') if plain => {
            if ui.view == View::Tree && ui.selected_terminal().is_none() {
                context_menu::open_selected(ui);
                return Some(Step::Continue);
            }
            return Some(match ui.selected_terminal() {
                Some(node) => Step::Send(terminal_request(ui, &node, &node)),
                None => Step::Continue,
            });
        }
        KeyCode::Char('o') if plain && ui.view != View::Focus => {
            toggle_order(ui);
            return Some(Step::Continue);
        }
        KeyCode::Char('u') if plain => {
            // Forget a pin whose terminal is gone. A selected missing tile wins;
            // otherwise the first missing pin, including one only shown in the sidebar.
            let selected = if ui.view.grid() {
                ui.tiles()
                    .get(ui.tile)
                    .filter(|t| t.id.is_empty())
                    .and_then(|t| t.pin)
                    .and_then(|p| ui.snapshot.workspace.pins.get(p))
                    .map(|p| p.key.clone())
            } else {
                ui.snapshot
                    .workspace
                    .pins
                    .iter()
                    .find(|pin| pin.id.is_empty() && !pin.key.is_empty())
                    .map(|pin| pin.key.clone())
            };
            let key = selected;
            return Some(match key {
                Some(key) => Step::Send(json!({
                    "op":"action","page":WORKSPACES,"action":format!("unpin:{key}"),
                    "view":view_state(ui),
                })),
                None => Step::Continue,
            });
        }
        KeyCode::Char(c) if plain => {
            let quick = ui
                .snapshot
                .terminal_actions
                .iter()
                .find(|a| a.quick.chars().eq([c]))
                .map(|a| a.id.clone());
            if let Some(action) = quick {
                return Some(quick_action(ui, &action));
            }
        }
        _ => {}
    }
    match ui.view {
        View::Tree => None,
        View::Desk => {
            match key.code {
                KeyCode::Char('+') if plain => return Some(quick_action(ui, "terminal.new-tab")),
                KeyCode::Enter => return Some(quick_action(ui, "terminal.attach")),
                KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down => {
                    let delta = if matches!(key.code, KeyCode::Left | KeyCode::Up) {
                        -1
                    } else {
                        1
                    };
                    view::desk::cycle(ui, matches!(key.code, KeyCode::Up | KeyCode::Down), delta);
                }
                KeyCode::PageUp => ui.move_tile(-1),
                KeyCode::PageDown => ui.move_tile(1),
                _ => return None,
            }
            Some(Step::Continue)
        }
        View::Tiles | View::Wall | View::Cube | View::Map => {
            let row = ui.tile_columns.max(1) as isize;
            if matches!(ui.view, View::Tiles | View::Wall)
                && key.modifiers.contains(KeyModifiers::ALT)
                && matches!(key.code, KeyCode::Up | KeyCode::Down)
            {
                return cube_key(ui, key);
            }
            if ui.view == View::Tiles
                && matches!(
                    key.code,
                    KeyCode::Left
                        | KeyCode::Right
                        | KeyCode::Up
                        | KeyCode::Down
                        | KeyCode::PageUp
                        | KeyCode::PageDown
                        | KeyCode::Home
                        | KeyCode::End
                )
            {
                let groups = view::cube_groups(ui, &ui.tiles());
                if let Some(members) = groups.iter().find(|g| g.contains(&ui.tile)) {
                    let at = members.iter().position(|i| *i == ui.tile).unwrap_or(0) as isize;
                    let page = ui.tiles_per_page.max(1) as isize;
                    let next = match key.code {
                        KeyCode::Home => 0,
                        KeyCode::End => members.len() as isize - 1,
                        KeyCode::PageUp => at - page,
                        KeyCode::PageDown => at + page,
                        KeyCode::Left | KeyCode::Up => at - 1,
                        _ => at + 1,
                    }
                    .clamp(0, members.len() as isize - 1) as usize;
                    ui.select_tile(members[next]);
                }
                return Some(Step::Continue);
            }
            if ui.view == View::Cube
                && let Some(step) = cube_key(ui, key)
            {
                return Some(step);
            }
            let page = ui.tiles_per_page.max(1) as isize;
            match key.code {
                KeyCode::Left => ui.move_tile(-1),
                KeyCode::Right => ui.move_tile(1),
                KeyCode::Up => ui.move_tile(-row),
                KeyCode::Down => ui.move_tile(row),
                KeyCode::PageUp => ui.move_tile(-page),
                KeyCode::PageDown => ui.move_tile(page),
                KeyCode::Home => ui.select_tile(0),
                KeyCode::End => ui.select_tile(usize::MAX),
                // The same menu as in Tree; double-click attaches, z opens Focus.
                KeyCode::Enter => {
                    return Some(match ui.selected_terminal() {
                        Some(node) => Step::Send(terminal_request(ui, &node, &node)),
                        None => toggle_fullscreen(ui),
                    });
                }
                _ => return None,
            }
            Some(Step::Continue)
        }
        View::Focus => Some(match key.code {
            // Not yet connected: watch first; watching: Enter asks for input.
            KeyCode::Enter if ui.embed.as_ref().is_some_and(|e| e.live()) => {
                quick_action(ui, "terminal.attach")
            }
            KeyCode::Enter => quick_action(ui, "terminal.watch"),
            // Arrows move to the terminal beside this one in its tab.
            KeyCode::Left => move_pane(ui, -1, 0),
            KeyCode::Right => move_pane(ui, 1, 0),
            KeyCode::Up => move_pane(ui, 0, -1),
            KeyCode::Down => move_pane(ui, 0, 1),
            KeyCode::Char('Z') => {
                toggle_zoom(ui);
                Step::Continue
            }
            _ => Step::Continue,
        }),
    }
}

/// Focus the terminal beside the current one in its tab.
fn move_pane(ui: &mut Ui, dx: i32, dy: i32) -> Step {
    let current = ui
        .terminal_node(&ui.focus_target)
        .map(|n| n.id.clone())
        .unwrap_or_default();
    if ui.tab_layout(&current).is_none() {
        ui.status = "This terminal is alone in its tab".into();
        ui.status_error = false;
        return Step::Continue;
    }
    match ui.neighbor(&current, dx, dy) {
        Some(id) => focus_pane(ui, &id),
        None => {
            ui.status = "No terminal that way in this tab".into();
            ui.status_error = false;
            Step::Continue
        }
    }
}

/// Move Focus to another terminal of the tab. The old one is detached and
/// keeps running; the new one starts read-only, like any Focus.
fn focus_pane(ui: &mut Ui, id: &str) -> Step {
    if ui.terminal_node(id).is_none() {
        ui.status = "Terminal disappeared; refresh and select it again".into();
        ui.status_error = true;
        return Step::Continue;
    }
    ui.pane_resize = None;
    if let Some(mut old) = ui.embed.take() {
        old.detach();
    }
    ui.reveal(id);
    ui.takeover_armed = false;
    ui.last_preview = None;
    ui.fullscreen_from = None;
    quick_action(ui, "terminal.watch")
}

/// One terminal alone, or its whole tab.
fn toggle_zoom(ui: &mut Ui) {
    let current = ui
        .terminal_node(&ui.focus_target)
        .map(|n| n.id.clone())
        .unwrap_or_default();
    if ui.tab_layout(&current).is_none() {
        ui.status = "This terminal is alone in its tab".into();
        ui.status_error = false;
        return;
    }
    ui.zoomed = !ui.zoomed;
    if !ui.zoomed {
        ui.fullscreen_from = None;
    }
    ui.last_preview = None;
    ui.status_error = false;
    ui.status = if ui.zoomed {
        "Zoomed · Z shows the whole tab".into()
    } else {
        "Whole tab · arrows move between its terminals · Z zooms".into()
    };
}

fn open_desk_scope(ui: &mut Ui, scope: &str) -> Step {
    let Some(pane) = ui.terminal_in_scope(scope) else {
        ui.status="This branch has no available pane. Refresh or select a live pane; no other workspace was opened.".into();
        ui.status_error = true;
        return Step::Continue;
    };
    if ui.embed.as_ref().is_some_and(|e| e.plan.node != pane) {
        ui.detach_inline();
    }
    ui.filter.clear();
    ui.searching = false;
    ui.pinned_only = false;
    ui.working_only = false;
    ui.fullscreen_from = None;
    ui.zoomed = false;
    ui.set_view(View::Desk);
    ui.reveal(&pane);
    ui.last_preview = None;
    ui.status = "Desk opened for the selected branch · Esc returns to Tree".into();
    ui.status_error = false;
    ui.sizes_changed = Some(Instant::now());
    Step::Continue
}
fn open_selected_desk(ui: &mut Ui) -> Step {
    if ui.view == View::Tree {
        let Some(scope) = ui
            .selected_row()
            .filter(|r| r.kind == Kind::Node)
            .map(|r| r.id)
        else {
            ui.status = "Select a workspace, tab or pane, then press F4 to open it in Desk.".into();
            ui.status_error = true;
            return Step::Continue;
        };
        return open_desk_scope(ui, &scope);
    }
    switch_view(ui, View::Desk)
}
fn switch_view(ui: &mut Ui, target: View) -> Step {
    if target != ui.view {
        ui.detach_inline();
    }
    if ui.view == View::Focus && target != View::Focus {
        ui.previous = target;
        close_focus(ui);
        return Step::Continue;
    }
    if target == View::Focus && ui.selected_terminal().is_none() {
        ui.status = "Select a terminal to focus".into();
        ui.status_error = true;
        return Step::Continue;
    }
    ui.set_view(target);
    ui.last_preview = None;
    // Remembered once it settles, like a panel size.
    ui.sizes_changed = Some(Instant::now());
    if target == View::Focus {
        // One terminal, full size. Z shows the tab once the window can hold it.
        ui.zoomed = true;
        return quick_action(ui, "terminal.watch");
    }
    Step::Continue
}

/// F11 expands the exact selected terminal, retaining its stream and Map geometry.
fn toggle_fullscreen(ui: &mut Ui) -> Step {
    if let Some(origin) = ui.fullscreen_from.take() {
        if origin != View::Focus {
            ui.set_view(origin);
        }
        ui.zoomed = false;
        ui.inline_screen = None;
        if let Some(embed) = ui.embed.as_mut() {
            embed.origin = None;
            embed.prefix = false;
        }
        ui.last_preview = None;
        ui.status = "Left fullscreen · returned to the same layout".into();
        ui.status_error = false;
        return Step::Continue;
    }
    let Some(selected) = ui.selected_terminal() else {
        ui.status = "Select a terminal to fill the screen".into();
        ui.status_error = true;
        return Step::Continue;
    };
    let origin = ui.view;
    let keep_stream = ui.embed.as_ref().is_some_and(|e| e.plan.node == selected);
    if origin != View::Focus {
        ui.set_view(View::Focus);
    }
    ui.fullscreen_from = Some(origin);
    ui.zoomed = true;
    ui.last_preview = None;
    ui.status = "Fullscreen · F11 or Back returns to the same layout".into();
    ui.status_error = false;
    if keep_stream || origin == View::Focus {
        Step::Continue
    } else {
        quick_action(ui, "terminal.watch")
    }
}

fn wall_preset(ui: &mut Ui, scope: &str) -> Step {
    leave_focus(ui);
    ui.switching = false;
    ui.searching = false;
    ui.filter.clear();
    ui.working_only = scope == "wall.working";
    ui.pinned_only = scope == "wall.pinned";
    ui.order = Order::Activity;
    ui.view = View::Wall;
    ui.select_tile(0);
    ui.last_preview = None;
    Step::Continue
}

fn open_switcher(ui: &mut Ui) -> Step {
    leave_focus(ui);
    ui.navigate(WORKSPACES);
    ui.view = View::Tree;
    ui.switching = true;
    ui.searching = true;
    ui.filter.clear();
    ui.select(0, true);
    ui.status =
        "Find a workspace, tab, pane or agent · Enter watches · Alt+1–9 opens a result".into();
    ui.status_error = false;
    Step::Continue
}
fn choose_switcher(ui: &mut Ui, rank: Option<usize>) -> Step {
    let node = match rank {
        Some(rank) => ui
            .rows()
            .into_iter()
            .filter(|r| r.kind == Kind::Node)
            .nth(rank)
            .map(|r| r.id),
        None => ui.selected_terminal(),
    };
    let Some(node) = node else {
        ui.status = "No matching terminal".into();
        return Step::Continue;
    };
    ui.switching = false;
    ui.searching = false;
    ui.filter.clear();
    ui.reveal(&node);
    Step::Send(terminal_request(ui, "terminal.watch", &node))
}

fn quick_action(ui: &mut Ui, action: &str) -> Step {
    if action == "terminal.new" || (action == "terminal.shell-below" && ui.snapshot.terminals == 0)
    {
        let node = ui.selected_terminal().unwrap_or_default();
        return Step::Send(json!({
            "op": "action",
            "page": WORKSPACES,
            "action": action,
            "node": node,
            "view": view_state(ui),
        }));
    }
    let Some(node) = ui.selected_terminal() else {
        ui.status = "Select a terminal first".into();
        ui.status_error = true;
        return Step::Continue;
    };
    if ui.view == View::Cube
        && action == "terminal.attach"
        && !ui
            .tile_hits
            .first()
            .is_some_and(|(rect, _)| rect.width >= 24 && rect.height >= 7)
    {
        ui.status = "Cube face too small to type. Enlarge it or select another terminal.".into();
        ui.status_error = false;
        return Step::Continue;
    }
    if let Some(embed) = ui.embed.as_ref()
        && embed.plan.node == node
        && embed.phase == embed::Phase::Connecting
        && matches!(action, "terminal.attach" | "terminal.watch")
    {
        // Pressing again would only start over; the status says what it waits on.
        ui.status = "Still connecting; Esc cancels".into();
        ui.status_error = false;
        return Step::Continue;
    }
    if let Some(embed) = ui.embed.as_mut()
        && embed.plan.node == node
        && embed.live()
    {
        // Already streaming this terminal: switch input mode in place.
        match action {
            "terminal.attach" => {
                embed.request_control();
                ui.status_error = false;
                return Step::Continue;
            }
            "terminal.watch" => {
                embed.observe();
                ui.status_error = false;
                return Step::Continue;
            }
            _ => {}
        }
    }
    ui.status = "Opening…".into();
    ui.status_error = false;
    Step::Send(terminal_request(ui, action, &node))
}

fn terminal_scroll(ui: &mut Ui, mouse: MouseEvent) -> bool {
    let up = match mouse.kind {
        MouseEventKind::ScrollUp => true,
        MouseEventKind::ScrollDown => false,
        _ => return false,
    };
    if ui.page != WORKSPACES {
        return false;
    }
    let point = ratatui::layout::Position::new(mouse.column, mouse.row);
    let tiles = ui.tiles();
    let id = ui
        .tile_hits
        .iter()
        .find(|(r, _)| r.contains(point))
        .and_then(|(_, i)| tiles.get(*i).map(|t| t.id.clone()))
        .or_else(|| {
            ui.screens
                .iter()
                .rev()
                .find(|(r, _, _)| r.contains(point))
                .map(|(_, id, _)| id.clone())
        })
        .or_else(|| {
            ui.pane_hits
                .iter()
                .find(|(r, _)| r.contains(point))
                .map(|(_, id)| id.clone())
        });
    let Some(id) = id else {
        return ui.view == View::Focus || (ui.view == View::Map && ui.map.area.contains(point));
    };
    select::wheel(ui, &id, mouse);
    if let Some(embed) = ui.embed.as_mut().filter(|e| e.plan.node == id)
        && embed.mouse(mouse, ui.settings.terminal_scroll_rows)
    {
        return true;
    }
    let amount = ui.settings.terminal_scroll_rows.min(200) as u16;
    let offset = ui.preview_offsets.entry(id).or_default();
    *offset = if up {
        offset.saturating_add(amount).min(200)
    } else {
        offset.saturating_sub(amount)
    };
    ui.last_preview = None;
    ui.preview_sent.clear();
    true
}

fn mouse_event(ui: &mut Ui, mouse: MouseEvent) -> Step {
    if mouse.kind == MouseEventKind::Down(event::MouseButton::Left) {
        ui.note_navigation();
    }
    if ui.text_drag.is_some() && ui.dialog.is_none() && ui.options.is_none() && ui.context.is_none()
    {
        if let Some(step) = select::desk_release(ui, mouse) {
            return step;
        }
        if mouse.kind == MouseEventKind::Drag(event::MouseButton::Left) && select::mouse(ui, mouse)
        {
            return Step::Continue;
        }
    }
    if let Some(step) = hotkey_bar::mouse(ui, mouse) {
        return step;
    }
    if ui.binding_search.is_some() {
        return Step::Continue;
    }

    ui.pointer = Some((mouse.column, mouse.row));
    if mouse.kind == MouseEventKind::Down(event::MouseButton::Right) {
        if ui.dialog.is_none() && ui.options.is_none() {
            context_menu::open(ui, mouse);
        }
        return Step::Continue;
    }
    if let Some(step) = context_menu::mouse(ui, mouse) {
        return step;
    }
    if mouse.kind == MouseEventKind::Down(event::MouseButton::Left)
        && ui.dialog.is_none()
        && ui.options.is_none()
    {
        let point = ratatui::layout::Position::new(mouse.column, mouse.row);
        if ui.view == View::Map
            && let Some((_, action, target)) = ui
                .map
                .toolbar_hits
                .iter()
                .find(|(r, _, _)| r.contains(point))
                .cloned()
        {
            if action == "actions" {
                context_menu::show(ui, &target, mouse.column, mouse.row);
                return Step::Continue;
            }
            if ui.terminal_node(&target).is_none_or(|n| n.conflicted) {
                ui.status = "Pane changed; refresh before using its controls.".into();
                ui.status_error = true;
                return Step::Continue;
            }
            map::choose(ui, &target);
            return match action.as_str() {
                "tree" => switch_view(ui, View::Tree),
                "shell" => quick_action(ui, "terminal.shell-below"),
                "fit" => {
                    map::reset(ui);
                    Step::Continue
                }
                _ => Step::Continue,
            };
        }
        if ui.fullscreen_back.is_some_and(|r| r.contains(point)) {
            return toggle_fullscreen(ui);
        }
        if ui.view == View::Map
            && let Some((_, id)) = ui
                .map
                .fullscreen_hits
                .iter()
                .find(|(r, _)| r.contains(point))
        {
            let id = id.clone();
            map::choose(ui, &id);
            return toggle_fullscreen(ui);
        }
    }
    let title_click = if mouse.kind == MouseEventKind::Up(event::MouseButton::Left) {
        match ui.map.drag.as_ref() {
            Some(map::Drag::Move { id, pointer, .. })
                if pointer.0.abs_diff(mouse.column) <= 1 && pointer.1.abs_diff(mouse.row) <= 1 =>
            {
                Some(id.clone())
            }
            _ => None,
        }
    } else {
        None
    };
    if map::mouse(ui, mouse) {
        if let Some(id) = title_click {
            ui.reveal(&id);
            return quick_action(ui, "terminal.attach");
        }
        return Step::Continue;
    }
    if ui.options.is_some() {
        options_mouse(ui, mouse);
        return Step::Continue;
    }
    let position = ratatui::layout::Position::new(mouse.column, mouse.row);
    if mouse.kind == MouseEventKind::Down(event::MouseButton::Left)
        && ui.search_area.is_some_and(|area| area.contains(position))
    {
        if let Some(mut embed) = ui.embed.take() {
            embed.detach();
        }
        ui.inline_screen = None;
        ui.searching = true;
        return Step::Continue;
    }
    if ui
        .detail_view
        .area
        .is_some_and(|area| area.contains(position))
    {
        match mouse.kind {
            MouseEventKind::ScrollDown => {
                ui.detail_view
                    .scroll_by(ui.settings.mouse_scroll_rows as isize);
                return Step::Continue;
            }
            MouseEventKind::ScrollUp => {
                ui.detail_view
                    .scroll_by(-(ui.settings.mouse_scroll_rows as isize));
                return Step::Continue;
            }
            _ => {}
        }
    }
    if ui.focus_tree_area.is_some_and(|r| r.contains(position)) {
        match mouse.kind {
            MouseEventKind::ScrollDown => {
                ui.focus_tree_offset = ui
                    .focus_tree_offset
                    .saturating_add(ui.settings.mouse_scroll_rows as usize)
            }
            MouseEventKind::ScrollUp => {
                ui.focus_tree_offset = ui
                    .focus_tree_offset
                    .saturating_sub(ui.settings.mouse_scroll_rows as usize)
            }
            MouseEventKind::Down(event::MouseButton::Left) => {
                if let Some((_, id)) = ui
                    .focus_tree_toggles
                    .iter()
                    .find(|(r, _)| r.contains(position))
                    .cloned()
                {
                    if !ui.collapsed.remove(&id) {
                        ui.collapsed.insert(id);
                    }
                } else if let Some((_, id, branch)) = ui
                    .focus_tree_hits
                    .iter()
                    .find(|(r, _, _)| r.contains(position))
                    .cloned()
                {
                    if branch {
                        if !ui.collapsed.remove(&id) {
                            ui.collapsed.insert(id);
                        }
                    } else if let Some(target) = ui.terminal_node(&id).map(|n| n.id.clone())
                        && ui
                            .terminal_node(&ui.focus_target)
                            .is_none_or(|n| n.id != target)
                    {
                        return focus_pane(ui, &target);
                    }
                }
            }
            _ => {}
        }
        return Step::Continue;
    }
    if ui.page == WORKSPACES
        && ui.view == View::Desk
        && (ui.rail.mouse(mouse) || view::desk::scroll(ui, mouse))
    {
        return Step::Continue;
    }
    if let Some(step) = focus_resize_mouse(ui, mouse) {
        return step;
    }
    if ui.view == View::Cube
        && (ui.dragging.is_some() || ui.handles.iter().any(|h| h.area.contains(position)))
        && let Some(step) = border_mouse(ui, mouse, position)
    {
        return step;
    }
    if terminal_scroll(ui, mouse) {
        return Step::Continue;
    }
    if select::mouse(ui, mouse)
        || (matches!(ui.view, View::Desk | View::Focus)
            && mouse.kind == MouseEventKind::Down(event::MouseButton::Left)
            && ui.text_drag.is_some())
    {
        return Step::Continue;
    }
    if ui.inline_screen.is_some()
        && let Some(embed) = ui.embed.as_mut()
        && (embed.mode == Mode::Control || embed.plan.adapter == "native-session")
        // Desk and Focus dispatch complete Herdr left clicks in desk_release.
        // Never leak an unmatched release from a divider or another pane.
        && !(matches!(ui.view, View::Desk | View::Focus)
            && embed.plan.adapter == "herdr-session"
            && matches!(mouse.kind, MouseEventKind::Up(event::MouseButton::Left)
                | MouseEventKind::Drag(event::MouseButton::Left)))
        && embed.mouse(mouse, ui.settings.terminal_scroll_rows)
    {
        return Step::Continue;
    }
    let p = ratatui::layout::Position::new(mouse.column, mouse.row);
    if let Some(step) = border_mouse(ui, mouse, p) {
        return step;
    }
    let tiles = ui.page == WORKSPACES && ui.view.grid();
    let row = ui.tile_columns.max(1) as isize;
    match mouse.kind {
        MouseEventKind::ScrollDown if tiles && ui.view == View::Cube => {
            cube_key(
                ui,
                KeyEvent::new(
                    if mouse.modifiers.contains(KeyModifiers::ALT) {
                        KeyCode::Down
                    } else {
                        KeyCode::Right
                    },
                    mouse.modifiers,
                ),
            );
        }
        MouseEventKind::ScrollUp if tiles && ui.view == View::Cube => {
            cube_key(
                ui,
                KeyEvent::new(
                    if mouse.modifiers.contains(KeyModifiers::ALT) {
                        KeyCode::Up
                    } else {
                        KeyCode::Left
                    },
                    mouse.modifiers,
                ),
            );
        }
        MouseEventKind::ScrollDown if tiles => ui.move_tile(row),
        MouseEventKind::ScrollUp if tiles => ui.move_tile(-row),
        MouseEventKind::ScrollDown if ui.view != View::Focus => {
            ui.move_by(ui.settings.mouse_scroll_rows as isize)
        }
        MouseEventKind::ScrollUp if ui.view != View::Focus => {
            ui.move_by(-(ui.settings.mouse_scroll_rows as isize))
        }
        MouseEventKind::Down(event::MouseButton::Left) => {
            if let Some(&(_, page)) = ui.nav_hits.iter().find(|(r, _)| r.contains(p)) {
                leave_focus(ui);
                ui.navigate(page);
            } else if let Some((_, id)) = ui.side_hits.iter().find(|(r, _)| r.contains(p)) {
                let id = id.clone();
                if let Some(key) = id.strip_prefix("unpin:") {
                    return Step::Send(json!({
                        "op": "action",
                        "page": WORKSPACES,
                        "action": format!("unpin:{key}"),
                        "view": view_state(ui),
                    }));
                }
                return jump_to(ui, &id);
            } else if let Some(&(_, view)) = ui.view_hits.iter().find(|(r, _)| r.contains(p)) {
                return switch_view(ui, view);
            } else if let Some((_, action)) = ui.quick_hits.iter().find(|(r, _)| r.contains(p)) {
                let action = action.clone();
                if let Some(index) = action
                    .strip_prefix("workspace:")
                    .and_then(|s| s.parse::<usize>().ok())
                {
                    ui.select_tile(index);
                    ui.clicked = None;
                    return Step::Continue;
                }
                return match action.as_str() {
                    "project.home-shell" => {
                        let node = ui.selected_terminal().unwrap_or_default();
                        Step::Send(terminal_request(ui, &action, &node))
                    }
                    "wall.all" | "wall.working" | "wall.pinned" => wall_preset(ui, &action),
                    "detach" => {
                        close_focus(ui);
                        Step::Continue
                    }
                    "desk.side" => {
                        ui.rail.right = !ui.rail.right;
                        Step::Continue
                    }
                    "desk.list" => {
                        ui.rail.panes = !ui.rail.panes;
                        Step::Continue
                    }
                    "sidebar" => {
                        toggle_sidebar(ui);
                        Step::Continue
                    }
                    "options" => {
                        open_options(ui);
                        Step::Continue
                    }
                    "focus.resize.hint" => {
                        ui.status = "Drag a divider, or Alt+arrows to resize. While attached: Ctrl+] then Alt+arrow.".into();
                        Step::Continue
                    }
                    "more" => match ui.selected_terminal() {
                        Some(node) => Step::Send(terminal_request(ui, &node, &node)),
                        None => Step::Continue,
                    },
                    _ => quick_action(ui, &action),
                };
            } else if let Some((_, id)) = ui
                .pane_hits
                .iter()
                .find(|(r, _)| ui.view != View::Cube && r.contains(p))
            {
                // Another terminal of the tab shown in Focus: move to it.
                let id = id.clone();
                if ui.view.grid() {
                    ui.desk_scope = None;
                    ui.reveal(&id);
                    if ui.selected_terminal().as_deref() != Some(id.as_str()) {
                        ui.status =
                            "Pane unavailable or filtered out. Clear the filter or refresh.".into();
                        ui.status_error = true;
                        return Step::Continue;
                    }
                    return quick_action(ui, "terminal.attach");
                }
                let current = ui.terminal_node(&ui.focus_target).map(|n| n.id.clone());
                if current.as_deref() != Some(id.as_str()) {
                    return focus_pane(ui, &id);
                }
            } else if let Some(&(_, index)) = ui.tile_hits.iter().rev().find(|(r, _)| r.contains(p))
            {
                if ui.view == View::Cube && index != ui.tile {
                    ui.cube_anchor = None;
                }
                ui.select_tile(index);
                if matches!(ui.view, View::Cube | View::Map) {
                    ui.clicked = None;
                    return quick_action(ui, "terminal.attach");
                }
                let again = ui.clicked.is_some_and(|(i, at)| {
                    i == index && at.elapsed() < Duration::from_millis(ui.settings.double_click_ms)
                });
                ui.clicked = Some((index, Instant::now()));
                if again {
                    return quick_action(ui, "terminal.attach");
                }
            } else if let Some((_, id)) = ui.tree_hits.iter().find(|(r, _)| r.contains(p)).cloned()
            {
                if ui.view == View::Desk {
                    ui.reveal(&id);
                    ui.desk_scope = ui
                        .desk_scopes
                        .iter()
                        .find(|(rect, _)| rect.contains(p))
                        .map(|(_, scope)| scope.clone());
                    return Step::Continue;
                }
                if !ui.select_id(&id) {
                    ui.status = "This tree row changed. Refresh and select it again.".into();
                    ui.status_error = true;
                    return Step::Continue;
                }
                let twice = ui.tree_clicked.as_ref().is_some_and(|(old, at)| {
                    old == &id && at.elapsed() < Duration::from_millis(ui.settings.double_click_ms)
                });
                ui.tree_clicked = Some((id, Instant::now()));
                if twice {
                    return open_selected_desk(ui);
                }
            } else if let Some(&(_, row)) = ui.list_hits.iter().find(|(r, _)| r.contains(p)) {
                ui.select(row, true);
            } else if ui.embed.is_some() {
                close_focus(ui);
            }
        }
        _ => {}
    }
    Step::Continue
}

/// The mouse while Options is open: a click on a row changes it, a click
/// outside closes, the wheel moves the choice.
fn options_mouse(ui: &mut Ui, mouse: MouseEvent) {
    let p = ratatui::layout::Position::new(mouse.column, mouse.row);
    let hit = ui
        .option_hits
        .iter()
        .find(|(r, _)| r.contains(p))
        .map(|&(_, i)| i);
    let Some(menu) = ui.options.as_mut() else {
        return;
    };
    let last = Item::ALL.len() - 1;
    match mouse.kind {
        MouseEventKind::ScrollDown => {
            menu.selected = menu
                .selected
                .saturating_add(ui.settings.choice_wheel_items as usize)
                .min(last);
            menu.moved = Some(Instant::now());
        }
        MouseEventKind::ScrollUp => {
            menu.selected = menu
                .selected
                .saturating_sub(ui.settings.choice_wheel_items as usize);
            menu.moved = Some(Instant::now());
        }
        MouseEventKind::Down(event::MouseButton::Left) => match hit {
            Some(i) => {
                menu.selected = i;
                change_option(ui, Item::ALL[i], true);
            }
            None if !ui.option_panel.contains(p) => ui.options = None,
            None => {}
        },
        _ => {}
    }
}

/// Borders move like pane borders in tmux or Herdr: press on one, drag,
/// release. A double click puts it back. None when the mouse is elsewhere.
/// Submit a single native mutation. The backend rechecks the captured complete
/// layout plus both terminal identities; never fake a resized preview locally.
fn pane_resize_request(
    ui: &mut Ui,
    divider: model::PaneDivider,
    layout: model::Layout,
    cells: i32,
) -> Step {
    let policy = &ui.snapshot.resize_settings;
    if !policy.validate() || layout.panes.len() as u64 > policy.pane_limit {
        ui.status = "Resize pane limit reached; review Terminals and discovery settings".into();
        ui.status_error = true;
        return Step::Continue;
    }
    let a = layout.panes.iter().find(|pane| pane.id == divider.leading);
    let b = layout.panes.iter().find(|pane| pane.id == divider.trailing);
    let Some((a, b)) = a.zip(b) else {
        return Step::Continue;
    };
    let minimum = policy.minimum(divider.horizontal);
    let (a_size, b_size) = if divider.horizontal {
        (a.w, b.w)
    } else {
        (a.h, b.h)
    };
    if i32::from(a_size) < minimum || i32::from(b_size) < minimum {
        ui.status = "Resize minimum changed; review the current divider".into();
        ui.status_error = true;
        return Step::Continue;
    }
    let cells = cells.clamp(
        (-(i32::from(a_size) - minimum)).max(-(policy.max_cells as i32)),
        (i32::from(b_size) - minimum).min(policy.max_cells as i32),
    );
    let cells = cells.clamp(divider.minimum, divider.maximum);
    if cells == 0 {
        ui.status = "Pane size unchanged".into();
        ui.status_error = false;
        return Step::Continue;
    }
    if ui.action_pending || ui.dialog.is_some() {
        ui.status = "Finish the current action before resizing panes".into();
        return Step::Continue;
    }
    if ui
        .tab_layout(&divider.leading)
        .is_none_or(|current| !current.same_geometry(&layout))
    {
        ui.status = "Pane layout changed; refresh and drag the divider again".into();
        ui.status_error = true;
        return Step::Continue;
    }
    ui.status = "Resizing terminal panes…".into();
    ui.status_error = false;
    Step::Send(
        json!({"op":"action","page":WORKSPACES,"action":"terminal.resize","node":divider.leading,
        "resize":{"peer":divider.trailing,"axis":if divider.horizontal {"horizontal"} else {"vertical"},"cells":cells,"layout":layout},"view":view_state(ui)}),
    )
}
fn focus_resize_key(ui: &mut Ui, key: KeyEvent) -> Option<Step> {
    if ui.page != WORKSPACES
        || !matches!(ui.view, View::Desk | View::Focus)
        || !key.modifiers.contains(KeyModifiers::ALT)
    {
        return None;
    }
    let (horizontal, delta, prefer_leading) = match key.code {
        KeyCode::Left => (true, -2, false),
        KeyCode::Right => (true, 2, true),
        KeyCode::Up => (false, -1, false),
        KeyCode::Down => (false, 1, true),
        _ => return None,
    };
    let current = ui
        .terminal_node(&ui.selected_terminal().unwrap_or_default())
        .map(|node| node.id.clone())
        .unwrap_or_default();
    if ui
        .tab_layout(&current)
        .is_some_and(|layout| layout.panes.len() as u64 > ui.snapshot.resize_settings.pane_limit)
    {
        ui.status = "Resize pane limit reached; review Terminals and discovery settings".into();
        ui.status_error = true;
        return Some(Step::Continue);
    }
    let divider = ui
        .pane_dividers
        .iter()
        .filter(|edge| {
            edge.horizontal == horizontal && (edge.leading == current || edge.trailing == current)
        })
        .min_by_key(|edge| {
            if prefer_leading {
                edge.leading != current
            } else {
                edge.trailing != current
            }
        })
        .cloned();
    let Some(divider) = divider.filter(|_| !ui.zoomed) else {
        ui.status = "Show a split tab to resize its panes".into();
        return Some(Step::Continue);
    };
    let Some(layout) = ui.tab_layout(&current).cloned() else {
        return Some(Step::Continue);
    };
    Some(pane_resize_request(ui, divider, layout, delta))
}
fn focus_resize_mouse(ui: &mut Ui, mouse: MouseEvent) -> Option<Step> {
    if ui.page != WORKSPACES || !matches!(ui.view, View::Focus | View::Desk) || ui.dialog.is_some()
    {
        return None;
    }
    let point = ratatui::layout::Position::new(mouse.column, mouse.row);
    match mouse.kind {
        MouseEventKind::Down(event::MouseButton::Left) => {
            let divider = ui
                .pane_dividers
                .iter()
                .find(|edge| edge.area.contains(point))?
                .clone();
            if ui.action_pending || ui.zoomed {
                return Some(Step::Continue);
            }
            let layout = ui.tab_layout(&divider.leading)?.clone();
            ui.pane_resize = Some(model::PaneResizeDrag {
                divider,
                layout,
                start: (mouse.column, mouse.row),
                cells: 0,
            });
            ui.status = "Drag to resize real panes · release to apply · Esc cancels".into();
            ui.status_error = false;
        }
        MouseEventKind::Drag(event::MouseButton::Left) => {
            let drag = ui.pane_resize.as_mut()?;
            drag.cells = drag.divider.cells(drag.start, (mouse.column, mouse.row));
            ui.status = format!(
                "Resize {:+} {} · release to apply · Esc cancels",
                drag.cells,
                if drag.divider.horizontal {
                    "columns"
                } else {
                    "rows"
                }
            );
        }
        MouseEventKind::Up(event::MouseButton::Left) => {
            let mut drag = ui.pane_resize.take()?;
            drag.cells = drag.divider.cells(drag.start, (mouse.column, mouse.row));
            return Some(pane_resize_request(
                ui,
                drag.divider,
                drag.layout,
                drag.cells,
            ));
        }
        _ => return None,
    }
    Some(Step::Continue)
}

fn border_mouse(ui: &mut Ui, mouse: MouseEvent, p: ratatui::layout::Position) -> Option<Step> {
    let under = ui.handles.iter().find(|h| h.area.contains(p)).copied();
    match mouse.kind {
        MouseEventKind::Down(event::MouseButton::Left) => {
            let handle = under?;
            let again = ui.handle_clicked.is_some_and(|(s, at)| {
                s == handle.split
                    && at.elapsed() < Duration::from_millis(ui.settings.double_click_ms)
            });
            ui.handle_clicked = Some((handle.split, Instant::now()));
            if again {
                ui.dragging = None;
                ui.sizes.reset(handle.split);
                resized(ui, handle.split);
            } else {
                ui.dragging = Some(handle);
            }
        }
        MouseEventKind::Drag(event::MouseButton::Left) => {
            let handle = ui.dragging?;
            if ui
                .sizes
                .set(handle.split, handle.value(mouse.column, mouse.row))
            {
                resized(ui, handle.split);
            }
        }
        MouseEventKind::Up(event::MouseButton::Left) => {
            ui.dragging.take()?;
        }
        MouseEventKind::Moved => {
            ui.hovered = under.map(|h| h.split);
            return None;
        }
        _ => return None,
    }
    Some(Step::Continue)
}

/// Keys that move a border: `<` `>` the Details border, `+` `-` the live
/// screen (tile size in Tiles), `=` every size back to its default. Alt and
/// an arrow move the same borders the way the arrow points.
fn resize_key(ui: &mut Ui, key: KeyEvent) -> bool {
    if ui.page == WORKSPACES
        && (ui.view == View::Cube
            || (ui.view.grid() && matches!(key.code, KeyCode::Up | KeyCode::Down)))
        && key.modifiers.contains(KeyModifiers::ALT)
        && matches!(
            key.code,
            KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down
        )
    {
        return false;
    }
    let cube = ui.page == WORKSPACES && ui.view == View::Cube;
    let tiles = ui.page == WORKSPACES && ui.view == View::Tiles;
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let (split, step) = match key.code {
        KeyCode::Char('<') if cube => (Split::CubeWidth, -5),
        KeyCode::Char('>') if cube => (Split::CubeWidth, 5),
        KeyCode::Char('+') if cube => (Split::CubeHeight, 5),
        KeyCode::Char('-' | '_') if cube => (Split::CubeHeight, -5),
        KeyCode::Char('<') => (Split::Details, 5),
        KeyCode::Char('>') => (Split::Details, -5),
        KeyCode::Left if alt => (Split::Details, 5),
        KeyCode::Right if alt => (Split::Details, -5),
        KeyCode::Char('+') if tiles => (Split::Tiles, 25),
        KeyCode::Char('-' | '_') if tiles => (Split::Tiles, -25),
        KeyCode::Char('+') if ui.page == WORKSPACES && ui.view == View::Desk => return false,
        KeyCode::Char('+') => (Split::Screen, 5),
        KeyCode::Char('-' | '_') => (Split::Screen, -5),
        KeyCode::Down if alt => (Split::Screen, 5),
        KeyCode::Up if alt => (Split::Screen, -5),
        KeyCode::Char('\\') => {
            toggle_sidebar(ui);
            return true;
        }
        KeyCode::Char('b') if !alt => {
            cycle_look(ui, true);
            return true;
        }
        KeyCode::Char('s') if key.modifiers.is_empty() => {
            toggle_saver(ui);
            return true;
        }
        KeyCode::Char('=') => {
            change_option(ui, Item::Reset, true);
            return true;
        }
        _ => return false,
    };
    let value = i32::from(ui.sizes.get(split)) + step;
    ui.sizes.set(split, value);
    resized(ui, split);
    true
}

/// Turn the screensaver on or off; the choice is remembered with the view.
/// Latest activity first, or as the backends lay terminals out; the
/// selected terminal stays selected.
fn toggle_order(ui: &mut Ui) {
    let selected = ui.selected_terminal();
    ui.order = match ui.order {
        Order::Activity => Order::Layout,
        Order::Layout => Order::Activity,
    };
    if let Some(id) = selected {
        ui.reveal(&id);
    }
    ui.sizes_changed = Some(Instant::now());
    ui.last_preview = None;
    ui.status_error = false;
    ui.status = match ui.order {
        Order::Activity => "Latest activity first · o keeps the layout order".into(),
        Order::Layout => "Layout order · o puts the latest activity first".into(),
    };
}

fn toggle_saver(ui: &mut Ui) {
    ui.saver.enabled = !ui.saver.enabled;
    ui.sizes_changed = Some(Instant::now());
    ui.status_error = false;
    let after = ui.theme.screensaver;
    ui.status = if !ui.saver.enabled {
        "Screensaver off · s turns it on".into()
    } else if !ui.theme.backdrop {
        "Screensaver on, but artwork needs true color, Unicode symbols \
         and an enabled background in Interface settings"
            .into()
    } else if after == 0 {
        "Screensaver on, but its idle delay is disabled in settings or the environment".into()
    } else {
        format!(
            "Screensaver on · starts after {} idle · s turns it off",
            idle(after)
        )
    };
}

/// Idle time in words: "45 s", "3 min", "1 min 30 s".
fn idle(seconds: u64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        (m, s) => format!("{m} min {s} s"),
    }
}

/// The screensaver may start only over the plain interface: not during the
/// splash, an action you started, a question, an open terminal, a search or
/// a drag.
/// Only an action's answer may move the page, provided no newer local navigation
/// supersedes it. Automatic refreshes leave the page as it is.
fn is_action(request: &Value) -> bool {
    request["op"] == "action"
}

fn may_rest(ui: &Ui) -> bool {
    ui.theme.backdrop
        && ui.splash.is_none()
        && !ui.action_pending
        && ui.dialog.is_none()
        && ui.options.is_none()
        && ui.binding_search.is_none()
        && ui.embed.is_none()
        && !ui.searching
        && ui.dragging.is_none()
        && !(ui.view == View::Desk && ui.page == WORKSPACES && ui.rail.dragging())
}

/// Deliberate keys, clicks, scrolls or paste restart the idle wait. True
/// when it woke the screensaver instead: that input does nothing else,
/// except s, which also turns the screensaver off.
fn saver_input(ui: &mut Ui, event: &Event) -> bool {
    let deliberate = match event {
        Event::Key(key) => key.kind != KeyEventKind::Release,
        Event::Mouse(mouse) => mouse.kind != MouseEventKind::Moved,
        Event::Paste(_) => true,
        _ => false,
    };
    if !deliberate || !ui.saver.touch(Instant::now()) {
        return false;
    }
    ui.paged_at = Some(Instant::now());
    if let Event::Key(key) = event
        && key.code == KeyCode::Char('s')
        && key.modifiers.is_empty()
    {
        toggle_saver(ui);
    }
    true
}

/// Leave the screensaver; the page fades back in.
fn wake(ui: &mut Ui) {
    if ui.saver.since.take().is_some() {
        ui.paged_at = Some(Instant::now());
    }
}

/// Follow the splash image request. Cache pixels once; camera motion only
/// changes the placement. The screensaver draws glitching block art instead.
fn show_picture(ui: &mut Ui, out: &mut impl Write) -> io::Result<()> {
    let wanted = ui.splash.as_ref().and_then(|splash| splash.hires);
    // Reassert the cached placement after each draw. Terminal clears can erase
    // placements without notifying us; pixels remain cached in the terminal.
    if wanted == ui.kitty_shown && (wanted.is_none() || ui.splash.is_some()) {
        return Ok(());
    }
    match wanted {
        Some(area) => graphics::place(out, area)?,
        None => graphics::remove(out, false)?,
    }
    ui.kitty_shown = wanted;
    Ok(())
}

/// Fold the sidebar to its icon rail, or open it at its previous width.
fn toggle_sidebar(ui: &mut Ui) {
    if ui.page == WORKSPACES && ui.view == View::Desk {
        ui.rail.toggle();
        return;
    }
    if ui.sizes.sidebar > 0 {
        ui.sidebar_open = ui.sizes.sidebar;
        ui.sizes.sidebar = 0;
    } else if ui.sidebar_open > 0 {
        ui.sizes.sidebar = ui.sidebar_open;
    } else {
        ui.sizes.reset(Split::Sidebar);
    }
    resized(ui, Split::Sidebar);
}

/// The next or previous background, where the terminal can show one.
fn cycle_look(ui: &mut Ui, forward: bool) {
    ui.status_error = false;
    if !ui.theme.backdrop {
        ui.status = "The background light and artwork need true color, \
                     Unicode symbols and an enabled background in Interface settings"
            .into();
        return;
    }
    // Four looks: three steps forward are one back.
    for _ in 0..if forward { 1 } else { 3 } {
        ui.look = ui.look.next();
    }
    ui.status = format!("Background: {} · b changes it", ui.look.describe());
    ui.sizes_changed = Some(Instant::now());
}

fn open_options(ui: &mut Ui) {
    ui.options = Some(OptionsMenu {
        opened: Some(Instant::now()),
        ..OptionsMenu::default()
    });
    ui.status = "Options: changes apply at once and are remembered".into();
    ui.status_error = false;
}

/// Keys while Options is open: arrows choose and change, the item's own
/// key changes it too, Esc or , closes.
fn options_key(ui: &mut Ui, key: KeyEvent) {
    let Some(menu) = ui.options.as_mut() else {
        return;
    };
    let last = Item::ALL.len() - 1;
    let item = Item::ALL[menu.selected.min(last)];
    match key.code {
        KeyCode::Esc | KeyCode::Char(',' | 'q') => {
            ui.options = None;
            ui.status = "Options closed · , opens them again".into();
            ui.status_error = false;
        }
        KeyCode::Up | KeyCode::Char('k') => {
            menu.selected = menu.selected.checked_sub(1).unwrap_or(last);
            menu.moved = Some(Instant::now());
        }
        KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
            menu.selected = if menu.selected >= last {
                0
            } else {
                menu.selected + 1
            };
            menu.moved = Some(Instant::now());
        }
        KeyCode::BackTab => {
            menu.selected = menu.selected.checked_sub(1).unwrap_or(last);
            menu.moved = Some(Instant::now());
        }
        KeyCode::PageUp => {
            menu.selected = menu
                .selected
                .saturating_sub(ui.settings.options_page_items as usize);
            menu.moved = Some(Instant::now());
        }
        KeyCode::PageDown => {
            menu.selected = menu
                .selected
                .saturating_add(ui.settings.options_page_items as usize)
                .min(last);
            menu.moved = Some(Instant::now());
        }
        KeyCode::Home => {
            menu.selected = 0;
            menu.moved = Some(Instant::now());
        }
        KeyCode::End => {
            menu.selected = last;
            menu.moved = Some(Instant::now());
        }
        KeyCode::Left if !item.is_action() => change_option(ui, item, false),
        KeyCode::Right if !item.is_action() => change_option(ui, item, true),
        KeyCode::Enter | KeyCode::Char(' ') => change_option(ui, item, true),
        KeyCode::Char(c) => {
            if let Some(item) = Item::by_key(c) {
                menu.selected = Item::ALL.iter().position(|i| *i == item).unwrap_or(0);
                change_option(ui, item, true);
            }
        }
        _ => {}
    }
}

/// Change one preference, say what it is now and remember it.
fn change_option(ui: &mut Ui, item: Item, forward: bool) {
    if let Some(menu) = ui.options.as_mut() {
        menu.moved = Some(Instant::now());
    }
    ui.status_error = false;
    match item {
        Item::Order => toggle_order(ui),
        Item::Sidebar => toggle_sidebar(ui),
        Item::Palette => {
            let all = theme::Palette::ALL;
            let index = all.iter().position(|p| *p == ui.theme.palette).unwrap_or(0);
            ui.theme.palette = all[(index as isize + if forward { 1 } else { -1 })
                .rem_euclid(all.len() as isize) as usize];
            ui.sizes_changed = Some(Instant::now());
            ui.status = format!("Theme: {}", ui.theme.palette.name());
        }
        Item::Look => cycle_look(ui, forward),
        Item::Saver => toggle_saver(ui),
        Item::Tiles => {
            let step = if forward { 25 } else { -25 };
            let value = i32::from(ui.sizes.get(Split::Tiles)) + step;
            ui.sizes.set(Split::Tiles, value);
            resized(ui, Split::Tiles);
        }
        Item::Settings => {
            ui.options = None;
            ui.navigate(4);
        }
        Item::Updates => {
            ui.options = None;
            ui.updates_requested = true;
        }
        Item::Reset => {
            ui.sizes = Sizes::default();
            ui.sizes_changed = Some(Instant::now());
            ui.status = "Panel sizes reset".into();
        }
        Item::Keys => {
            ui.hide_keys = !ui.hide_keys;
            ui.sizes_changed = Some(Instant::now());
            ui.status = if ui.hide_keys {
                "Key bar hidden · ? shows it".into()
            } else {
                "Key bar shown · ? hides it".into()
            };
        }
        Item::Motion if ui.still => {
            ui.status = "Reduced motion is enabled in Interface settings or the environment; \
                         change that preference to enable transitions"
                .into();
        }
        _ => {
            let Some(name) = item.switch() else {
                return;
            };
            let on = !ui.prefs.get(name).unwrap_or(true);
            ui.prefs.set(name, on);
            if item == Item::Motion {
                ui.theme.reduced_motion = !on;
            }
            ui.last_preview = None;
            ui.sizes_changed = Some(Instant::now());
            ui.status = format!(
                "{}: {} · , Options",
                item.label(),
                options::value(ui, item).to_lowercase()
            );
        }
    }
}

/// A terminal clicked in the sidebar: selected in Workspaces; clicked again
/// while selected, opened in Focus.
fn jump_to(ui: &mut Ui, id: &str) -> Step {
    let again = ui.page == WORKSPACES && ui.selected_terminal().as_deref() == Some(id);
    if ui.page != WORKSPACES {
        ui.navigate(WORKSPACES);
    }
    ui.reveal(id);
    if ui.selected_terminal().as_deref() != Some(id) {
        // Hidden by a search or the pinned-only filter: show everything.
        ui.filter.clear();
        ui.searching = false;
        ui.pinned_only = false;
        ui.reveal(id);
    }
    ui.last_preview = None;
    if again {
        return toggle_fullscreen(ui);
    }
    Step::Continue
}

/// Say the new size and remember it once it settles.
fn resized(ui: &mut Ui, split: Split) {
    if matches!(split, Split::CubeWidth | Split::CubeHeight) {
        ui.inline_screen = None;
        if let Some(embed) = ui.embed.as_mut() {
            embed.origin = None;
        }
        ui.moved_at = None;
    }
    ui.status = split.describe(ui.sizes.get(split));
    ui.status_error = false;
    ui.sizes_changed = Some(Instant::now());
}

/// A key or a click skips the splash; it is not passed on.
fn skips_splash(event: &Event) -> bool {
    match event {
        Event::Key(key) => key.kind != KeyEventKind::Release,
        Event::Mouse(mouse) => matches!(mouse.kind, MouseEventKind::Down(_)),
        _ => false,
    }
}

/// Whether setup may open its question: not over the splash, which the
/// question would end at once, and not while an answer is awaited.
fn setup_due(ui: &Ui) -> bool {
    ui.splash.is_none() && !ui.busy && !ui.action_pending
}

/// Close the splash; the page fades in behind it.
fn end_splash(ui: &mut Ui) {
    if ui.splash.take().is_some() {
        ui.paged_at = Some(Instant::now());
    }
}

/// Redraw quickly only while something moves; idle frames stay cheap.
fn needs_frame(ui: &Ui, focused: bool, elapsed: Duration) -> bool {
    if !focused {
        return false;
    }
    if elapsed >= Duration::from_secs(1) {
        return true;
    }
    if !ui.theme.animated() {
        return false;
    }
    if let Some(start) = ui.saver.since {
        // Keep the intro smooth, then avoid full-screen redraws at 20 Hz all night.
        return start.elapsed() < Duration::from_secs(3) || elapsed >= Duration::from_millis(200);
    }
    let recent = |instant: Option<Instant>| {
        instant
            .is_some_and(|at| at.elapsed() < Duration::from_millis(ui.settings.animation_window_ms))
    };
    ui.splash.is_some()
        || ui.busy
        || recent(ui.moved_at)
        || recent(ui.paged_at)
        || ui.options.as_ref().is_some_and(|menu| recent(menu.moved))
}

fn frame_interval(ui: &Ui) -> Duration {
    let recent = |at: Option<Instant>| {
        at.is_some_and(|t| t.elapsed() < Duration::from_millis(ui.settings.animation_window_ms))
    };
    if ui
        .embed
        .as_ref()
        .is_some_and(|e| !matches!(e.phase, embed::Phase::Ended(_)))
    {
        // A streaming terminal redraws as its output arrives.
        Duration::from_millis(ui.settings.live_frame_ms)
    } else if !ui.observers.is_empty() {
        Duration::from_millis(ui.settings.live_frame_ms.max(50))
    } else if ui.splash.is_some() && ui.theme.animated() {
        Duration::from_millis(ui.settings.animation_frame_ms)
    } else if ui.saver.since.is_some() {
        Duration::from_millis(if ui.theme.animated() {
            ui.settings.saver_frame_ms
        } else {
            ui.settings.still_saver_frame_ms
        })
    } else if !ui.theme.animated() {
        Duration::from_millis(ui.settings.reduced_motion_frame_ms)
    } else if ui.busy
        || recent(ui.moved_at)
        || recent(ui.paged_at)
        || ui.options.as_ref().is_some_and(|menu| recent(menu.moved))
    {
        Duration::from_millis(ui.settings.animation_frame_ms)
    } else {
        Duration::from_millis(ui.settings.idle_frame_ms)
    }
}

/// Right unfolds; Left folds, or moves to the parent of a folded/leaf node.
fn fold(ui: &mut Ui, open: bool) {
    let Some(row) = ui.selected_row().filter(|r| r.kind == Kind::Node) else {
        return;
    };
    if open {
        ui.collapsed.remove(&row.id);
    } else if row.children && !ui.collapsed.contains(&row.id) {
        ui.collapsed.insert(row.id);
    } else if !row.parent.is_empty() {
        ui.select_id(&row.parent);
    }
}

/// The backend request for the selected row, if it needs the backend at all.
fn activate(ui: &mut Ui) -> Option<Value> {
    let row = ui.selected_row()?;
    let request = match row.kind {
        Kind::Header => return None,
        Kind::Node => {
            let actionable = ui
                .snapshot
                .tree
                .get(row.source)
                .is_some_and(|n| n.actionable);
            // Groups fold locally; selecting one can never act on its children.
            if row.children && !actionable {
                if !ui.collapsed.remove(&row.id) {
                    ui.collapsed.insert(row.id);
                }
                return None;
            }
            terminal_request(ui, &row.id, &row.id)
        }
        Kind::Action | Kind::Entry => {
            json!({"op":"action","page":ui.page,"action":row.id,"view":view_state(ui)})
        }
    };
    ui.status = format!("Opening {}…", row.title);
    ui.status_error = false;
    Some(request)
}

#[cfg(test)]
mod cli_tests {
    use super::*;
    fn scope_tree() -> Ui {
        let mut ui = Ui {
            page: WORKSPACES,
            view: View::Tree,
            ..Default::default()
        };
        ui.snapshot.demo = true;
        for (id, parent, kind, children, tile) in [
            ("workspace-a", "", "workspace", true, false),
            ("tab-a", "workspace-a", "tab", true, false),
            ("pane-a", "tab-a", "pane", false, true),
            ("workspace-b", "", "workspace", true, false),
            ("tab-b", "workspace-b", "tab", true, false),
            ("pane-b", "tab-b", "pane", true, true),
            ("agent-b", "pane-b", "agent session", false, false),
            ("empty", "", "workspace", false, false),
        ] {
            ui.snapshot.tree.push(crate::model::Node {
                id: id.into(),
                parent: parent.into(),
                kind: kind.into(),
                label: "Same label".into(),
                backend: "herdr".into(),
                children,
                tile: tile.then(|| crate::model::Tile {
                    title: id.into(),
                    ..Default::default()
                }),
                ..Default::default()
            });
        }
        ui
    }
    #[test]
    fn idle_paint_is_independent_of_polling_and_animations() {
        let mut ui = Ui::default();
        ui.theme.reduced_motion = false;
        assert!(!needs_frame(&ui, true, Duration::from_millis(100)));
        assert!(needs_frame(&ui, true, Duration::from_secs(1)));
        ui.moved_at = Some(Instant::now());
        assert!(needs_frame(&ui, true, Duration::ZERO));
        assert!(!needs_frame(&ui, false, Duration::from_secs(3)));
        ui.theme.reduced_motion = true;
        assert!(!needs_frame(&ui, true, Duration::ZERO));
    }

    #[test]
    fn desk_refreshes_an_unselected_pane_without_native_geometry_or_clicks() {
        let mut ui = scope_tree();
        ui.snapshot.tree[5].parent = "tab-a".into();
        ui.set_view(View::Desk);
        ui.reveal("pane-a");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 36)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        assert_eq!(ui.preview_targets, ["pane-a", "pane-b"]);
        assert!(ui.pane_dividers.is_empty());
        assert!(ui.view_hits.iter().any(|(_, view)| *view == View::Tree));
        for marker in ["FIRST", "NEXT"] {
            let text = format!(
                "{}\x1b[32m{marker}\x1b[0m\n{}",
                "x".repeat(132),
                "\n".repeat(48)
            );
            ui.previews.insert("pane-b".into(), Preview::new(&text, ""));
            terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
            let buf = terminal.backend().buffer();
            let rect = ui
                .pane_hits
                .iter()
                .find(|(_, id)| id == "pane-b")
                .unwrap()
                .0;
            assert!((rect.y..rect.bottom()).any(|y| {
                (rect.x..rect.right())
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    .contains(marker)
            }));
            assert_eq!(ui.selected_terminal().as_deref(), Some("pane-a"));
        }
    }

    #[test]
    fn desk_has_fitted_live_screens_without_polling_and_restores_cached_frames_on_return() {
        let mut ui = scope_tree();
        ui.snapshot.demo = false;
        ui.set_view(View::Desk);
        ui.reveal("pane-a");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 36)).unwrap();
        let draw =
            |ui: &mut Ui, terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>| {
                terminal.draw(|f| view::draw(f, ui)).unwrap();
                desk_observers::prune(ui);
                terminal
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .map(|c| c.symbol())
                    .collect::<String>()
            };
        let id = "pane-a";
        let identity = daedalus_tui::core::identity::TerminalId {
            backend: daedalus_tui::core::identity::Backend::Herdr,
            endpoint: "fixture".into(),
            pane: id.into(),
            generation: "term_fixture".into(),
        };
        ui.snapshot.tree[2].terminal_key = serde_json::to_string(&identity).unwrap();
        draw(&mut ui, &mut terminal);
        assert!(previews_due(&ui));
        assert_eq!(next_preview_batch(&mut ui)["desk"], true);
        let size = ui.desk_sizes[id];
        let plan = Plan {
            adapter: "herdr-session".into(),
            mode: "observe".into(),
            node: id.into(),
            argv: idle_stream_argv(),
            ..Default::default()
        };
        let mut observer = Embed::start(plan, size.0, size.1).unwrap();
        observer.preview_access =
            Some(daedalus_tui::app::pane_access::PreviewAccess::new(&identity).unwrap());
        ui.previews.insert(id.into(), Preview::new("CAPTURED", ""));
        ui.observers.insert(id.into(), observer);
        let initial = draw(&mut ui, &mut terminal);
        assert!(initial.contains("CAPTURED") && !initial.contains("Reading screen"));
        let stream = ui.observers.get_mut(id).unwrap();
        stream.phase = embed::Phase::Live;
        stream.parser.process(b"FITTED");
        assert!(draw(&mut ui, &mut terminal).contains("FITTED"));
        assert!(!previews_due(&ui));
        ui.reveal("pane-b");
        draw(&mut ui, &mut terminal);
        assert!(ui.observers.is_empty() && ui.desk_frames.contains_key(id));
        assert!(previews_due(&ui));
        ui.reveal(id);
        let returned = draw(&mut ui, &mut terminal);
        assert!(returned.contains("FITTED") && !returned.contains("Reading screen"));
        assert!(desk_observers::settling(&ui));
        ui.snapshot.tree[2].terminal_key = "replacement".into();
        assert!(!draw(&mut ui, &mut terminal).contains("FITTED"));
    }
    #[test]
    fn placement_map_and_direction_buttons_use_exact_live_keys() {
        use crate::model::{Layout, LayoutPane};
        let mut ui = scope_tree();
        ui.snapshot.tree[5].parent = "tab-a".into();
        ui.snapshot.tree[2].terminal_key = "first".into();
        ui.snapshot.tree[5].terminal_key = "second".into();
        ui.snapshot.tree[1].layout = Some(Layout {
            width: 100,
            height: 32,
            panes: vec![
                LayoutPane {
                    id: "pane-a".into(),
                    w: 49,
                    h: 32,
                    ..Default::default()
                },
                LayoutPane {
                    id: "pane-b".into(),
                    x: 50,
                    w: 50,
                    h: 32,
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        ui.dialog = Some(Dialog::from(
            json!({"mode":"choose","title":"Choose pane location",
            "locations":[{"key":"first","id":"a","place":"One","title":"Same","here":true,"native":false},
                {"key":"second","id":"b","place":"One","title":"Same","here":false,"native":false}],
            "options":[["0","A",""],["right:0","A",""],["1","B",""],["right:1","B",""]]}),
        ));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(110, 32)).unwrap();
        let click = |ui: &mut Ui, rect: ratatui::layout::Rect| {
            dialog_mouse(
                ui,
                MouseEvent {
                    kind: MouseEventKind::Down(event::MouseButton::Left),
                    column: rect.x,
                    row: rect.y,
                    modifiers: KeyModifiers::NONE,
                },
            )
        };
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let cell = ui
            .dialog_hits
            .iter()
            .find(|(r, i)| *i == 2 && r.height > 2)
            .unwrap()
            .0;
        click(&mut ui, cell);
        assert_eq!(ui.dialog.as_ref().unwrap().selected, 2);
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let button = ui
            .dialog_hits
            .iter()
            .find(|(r, i)| *i == 3 && r.height == 1)
            .unwrap()
            .0;
        click(&mut ui, button);
        assert_eq!(ui.dialog.as_ref().unwrap().selected, 3);
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let content = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>();
        assert!(
            content.contains("Right") && content.contains("+ NEW") && content.contains("Review")
        );
        assert!(ui.dialog.as_ref().unwrap().location_review.is_some());
        ui.dialog.as_mut().unwrap().move_location(-1);
        assert_eq!(ui.dialog.as_ref().unwrap().selected, 1);
    }
    #[test]
    fn desk_renders_two_independent_live_screens_and_releases_hidden_observers() {
        let mut ui = scope_tree();
        ui.snapshot.demo = false;
        ui.snapshot.tree[5].parent = "tab-a".into();
        ui.set_view(View::Desk);
        ui.reveal("pane-a");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 36)).unwrap();
        for id in ["pane-a", "pane-b"] {
            let plan = Plan {
                adapter: "herdr-session".into(),
                mode: "observe".into(),
                node: id.into(),
                argv: idle_stream_argv(),
                ..Default::default()
            };
            let mut observer = Embed::start(plan, 37, 64).unwrap();
            let identity = daedalus_tui::core::identity::TerminalId {
                backend: daedalus_tui::core::identity::Backend::Herdr,
                endpoint: "fixture".into(),
                pane: id.into(),
                generation: "term_fixture".into(),
            };
            observer.preview_access =
                Some(daedalus_tui::app::pane_access::PreviewAccess::new(&identity).unwrap());
            ui.snapshot
                .tree
                .iter_mut()
                .find(|n| n.id == id)
                .unwrap()
                .terminal_key = serde_json::to_string(&identity).unwrap();
            observer.phase = embed::Phase::Live;
            observer
                .parser
                .process(format!("\x1b[2J\x1b[1;1H{id}\x1b[4;6Hfirst").as_bytes());
            ui.observers.insert(id.into(), observer);
            ui.previews.insert(id.into(), Preview::new("OUTDATED", ""));
        }
        for content in ["first", "later"] {
            terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
            desk_observers::prune(&mut ui);
            assert_eq!(ui.observers.len(), 2);
            assert!(ui.embed.is_none());
            assert_eq!(ui.selected_terminal().as_deref(), Some("pane-a"));
            let buf = terminal.backend().buffer();
            for (r, id) in &ui.pane_hits {
                assert_eq!(ui.observers[id].viewport, (r.height - 2, r.width - 2));
                let row = |y| {
                    (r.x + 1..r.right() - 1)
                        .map(|x| buf[(x, y)].symbol())
                        .collect::<String>()
                };
                assert!(row(r.y + 1).starts_with(id));
                assert!(row(r.y + 4).starts_with(&format!("     {content}")));
            }
            for observer in ui.observers.values_mut() {
                observer.parser.process(b"\x1b[4;6Hlater");
            }
        }
        assert!(!previews_due(&ui));
        ui.preview_offsets.insert("pane-b".into(), 5);
        assert_eq!(next_preview_batch(&mut ui)["nodes"], json!(["pane-b"]));
        desk_observers::sync(&mut ui, "pane-b", &json!({"error":"read timeout"}));
        desk_observers::prune(&mut ui);
        assert_eq!(ui.observers.len(), 2);
        // A scrolled background pane enters typing at the live bottom.
        // Clicking away must return the same parser, not the history capture.
        let control = idle_stream_argv();
        open_embed(
            &mut ui,
            &json!({
                "adapter":"herdr-session","mode":"control","node":"pane-b",
                "argv":control, "control_argv":control, "observe_argv":["observe"]
            }),
        );
        assert!(!ui.preview_offsets.contains_key("pane-b"));
        assert!(!ui.previews.contains_key("pane-b"));
        let stream = ui.embed.as_mut().unwrap();
        assert!(stream.live());
        stream.observe();
        assert!(stream.live() && stream.desk_watch());
        stream.request_control();
        assert!(stream.live() && stream.mode == Mode::Control);
        ui.reveal("pane-a");
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        desk_observers::prune(&mut ui);
        assert!(ui.embed.is_none());
        let background = &ui.observers["pane-b"];
        assert!(background.live() && background.mode == Mode::Observe);
        assert!(background.parser.screen().contents().contains("later"));
        assert!(!previews_due(&ui));
        ui.snapshot
            .tree
            .iter_mut()
            .find(|n| n.id == "pane-b")
            .unwrap()
            .terminal_key = "replacement".into();
        desk_observers::prune(&mut ui);
        assert!(!ui.observers.contains_key("pane-b") && !ui.previews.contains_key("pane-b"));
        assert!(ui.observers.contains_key("pane-a"));
        // Simulate the fixture answering the resize request with a fitted frame.
        let size = ui.observers["pane-a"].viewport;
        ui.observers
            .get_mut("pane-a")
            .unwrap()
            .parser
            .screen_mut()
            .set_size(size.0, size.1);
        ui.preview_targets.clear();
        desk_observers::prune(&mut ui);
        assert!(ui.observers.is_empty());
        assert!(!ui.desk_frames.contains_key("pane-b"));
        assert!(
            ui.desk_frames["pane-a"]
                .screen
                .screen()
                .contents()
                .contains("later")
        );
        ui.preview_targets.push("pane-a".into());
        ui.desk_switched = Some(Instant::now());
        assert!(desk_observers::settling(&ui));
        assert!(desk_observers::saved(&mut ui, "pane-a", size));
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
                .contains("later")
        );
        ui.set_view(View::Tree);
        desk_observers::prune(&mut ui);
        assert!(ui.desk_frames.is_empty());
    }
    #[test]
    fn empty_desk_requests_a_home_shell_without_a_nonexistent_pane() {
        let mut ui = scope_tree();
        ui.snapshot.tree.clear();
        ui.set_view(View::Desk);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 36)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let rect = ui
            .quick_hits
            .iter()
            .find(|(_, id)| id == "project.home-shell")
            .unwrap()
            .0;
        let Step::Send(req) = mouse_event(
            &mut ui,
            MouseEvent {
                kind: MouseEventKind::Down(event::MouseButton::Left),
                column: rect.x,
                row: rect.y,
                modifiers: KeyModifiers::NONE,
            },
        ) else {
            panic!("missing shell request")
        };
        assert_eq!(req["action"], "project.home-shell");
        assert!(req.get("node").is_none());
    }
    #[test]
    fn desk_drag_copies_an_unselected_pane_without_attaching_and_click_still_attaches() {
        let mut ui = scope_tree();
        ui.snapshot.tree[5].parent = "tab-a".into();
        ui.set_view(View::Desk);
        ui.reveal("pane-a");
        ui.previews
            .insert("pane-b".into(), Preview::new("other pane", ""));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 36)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let rect = ui
            .screens
            .iter()
            .find(|(_, id, _)| id == "pane-b")
            .unwrap()
            .0;
        let left = event::MouseButton::Left;
        let mouse = |kind, dx| MouseEvent {
            kind,
            column: rect.x + dx,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        };
        assert!(matches!(
            mouse_event(&mut ui, mouse(MouseEventKind::Down(left), 4)),
            Step::Continue
        ));
        assert!(matches!(
            mouse_event(&mut ui, mouse(MouseEventKind::Drag(left), 0)),
            Step::Continue
        ));
        assert_eq!(select::text(&ui).as_deref(), Some("other"));
        assert!(matches!(
            mouse_event(&mut ui, mouse(MouseEventKind::Up(left), 0)),
            Step::Continue
        ));
        assert_eq!(ui.status, clipboard::COPY_STATUS);
        assert!(ui.selection_copied);
        assert!(matches!(
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
            ),
            Step::Continue
        ));
        assert!(ui.selection.is_none());
        assert_eq!(ui.selected_terminal().as_deref(), Some("pane-a"));
        assert!(matches!(
            mouse_event(&mut ui, mouse(MouseEventKind::Down(left), 1)),
            Step::Continue
        ));
        let Step::Send(req) = mouse_event(&mut ui, mouse(MouseEventKind::Up(left), 1)) else {
            panic!("expected attach on release")
        };
        assert_eq!(req["action"], "terminal.attach");
        assert_eq!(ui.selected_terminal().as_deref(), Some("pane-b"));
        ui.text_click = Some(("pane-b".into(), (0, 1), Instant::now()));
        mouse_event(&mut ui, mouse(MouseEventKind::Down(left), 1));
        assert!(matches!(
            mouse_event(&mut ui, mouse(MouseEventKind::Up(left), 1)),
            Step::Continue
        ));
        assert_eq!(select::text(&ui).as_deref(), Some("other"));
    }
    #[test]
    fn desk_plus_buttons_target_the_displayed_workspace_and_pane() {
        let mut ui = scope_tree();
        ui.snapshot.tree[5].agent = true;
        ui.set_view(View::Desk);
        ui.reveal("pane-b");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 36)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        assert_eq!(ui.preview_targets, ["pane-b"]);
        assert_eq!(view_state(&ui)["mode"], "tree");
        let click = |r: ratatui::layout::Rect, button| MouseEvent {
            kind: MouseEventKind::Down(button),
            column: r.x + 1,
            row: r.y,
            modifiers: KeyModifiers::NONE,
        };
        assert!(ui.view_hits.iter().any(|(_, v)| *v == View::Cube));
        for action in [
            "project.home-shell",
            "terminal.new-tab",
            "terminal.quick-fork",
        ] {
            let rect = ui.quick_hits.iter().find(|(_, id)| id == action).unwrap().0;
            let Step::Send(req) = mouse_event(&mut ui, click(rect, event::MouseButton::Left))
            else {
                panic!("missing request: {action}")
            };
            assert_eq!(req["action"], action);
            assert_eq!(req["node"], "pane-b");
            if action == "project.home-shell" {
                let last = ui
                    .desk_scopes
                    .iter()
                    .find(|(_, id)| id == "workspace-b")
                    .unwrap()
                    .0;
                assert_eq!(rect.y, last.bottom());
                assert_eq!(terminal.backend().buffer()[(rect.x, rect.y)].symbol(), "+");
            }
        }
        let pane = ui.pane_hits[0].0;
        let Step::Send(req) = mouse_event(&mut ui, click(pane, event::MouseButton::Left)) else {
            panic!("expected attach");
        };
        assert_eq!(req["action"], "terminal.attach");
        assert_eq!(req["node"], "pane-b");
        ui.pane_hits[0].1 = "stale".into();
        assert!(matches!(
            mouse_event(&mut ui, click(pane, event::MouseButton::Left)),
            Step::Continue
        ));
        ui.pane_hits[0].1 = "pane-b".into();
        mouse_event(&mut ui, click(pane, event::MouseButton::Right));
        assert_eq!(ui.context.as_ref().unwrap().target, "pane-b");
        ui.context = None;
        let space = ui
            .tree_hits
            .iter()
            .find(|(_, id)| id == "pane-a")
            .unwrap()
            .0;
        mouse_event(&mut ui, click(space, event::MouseButton::Left));
        assert_eq!(ui.selected_terminal().as_deref(), Some("pane-a"));
        ui.reset_hit_regions();
        assert!(ui.tree_hits.is_empty() && ui.quick_hits.is_empty());
    }
    #[test]
    fn tree_groups_open_the_correct_map_by_f4_or_ctrl_enter_and_empty_groups_do_not_jump() {
        for key in [
            KeyEvent::new(KeyCode::F(4), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL),
        ] {
            let mut ui = scope_tree();
            ui.select_id("workspace-b");
            ui.last_selected = "agent-b".into();
            ui.pinned_only = true;
            ui.collapsed.insert("workspace-b".into());
            assert!(matches!(key_event(&mut ui, key), Step::Continue));
            assert_eq!(ui.view, View::Desk);
            assert_eq!(ui.selected_terminal().as_deref(), Some("pane-b"));
            assert!(!ui.pinned_only);
            assert!(matches!(
                key_event(&mut ui, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
                Step::Continue
            ));
            assert_eq!(ui.view, View::Tree);
            assert_eq!(ui.selected_terminal().as_deref(), Some("pane-b"));
        }
        let mut ui = scope_tree();
        ui.select_id("empty");
        key_event(&mut ui, KeyEvent::new(KeyCode::F(4), KeyModifiers::NONE));
        assert_eq!(ui.view, View::Tree);
        assert!(ui.status_error && ui.status.contains("no available pane"));
        assert!(ui.within_scope("pane-b", "workspace-b"));
        assert!(!ui.within_scope("pane-a", "workspace-b"));
    }
    #[test]
    fn tree_double_click_uses_the_drawn_id_and_shift_f10_opens_group_actions() {
        let mut ui = scope_tree();
        ui.select_id("tab-b");
        key_event(&mut ui, KeyEvent::new(KeyCode::F(10), KeyModifiers::SHIFT));
        assert_eq!(ui.context.as_ref().unwrap().target, "tab-b");
        key_event(&mut ui, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        let hit = ratatui::layout::Rect::new(3, 8, 30, 1);
        ui.tree_hits = vec![(hit, "tab-b".into())];
        ui.list_hits = vec![(hit, 0)];
        let click = MouseEvent {
            kind: MouseEventKind::Down(event::MouseButton::Left),
            column: 4,
            row: 8,
            modifiers: KeyModifiers::NONE,
        };
        mouse_event(&mut ui, click);
        mouse_event(&mut ui, click);
        assert_eq!(ui.view, View::Desk);
        assert_eq!(ui.selected_terminal().as_deref(), Some("pane-b"));
        assert!(ui.tree_hits.is_empty());
    }
    #[test]
    fn hotkey_buttons_share_the_keyboard_actions_and_restore_hidden_controls() {
        let mut ui = scope_tree();
        ui.select_id("tab-b");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(180, 40)).unwrap();
        let click = |r: ratatui::layout::Rect| MouseEvent {
            kind: MouseEventKind::Down(event::MouseButton::Left),
            column: r.x,
            row: r.y,
            modifiers: KeyModifiers::NONE,
        };
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let rect = ui
            .quick_hits
            .iter()
            .find(|(_, id)| id == "bar:actions")
            .unwrap()
            .0;
        mouse_event(&mut ui, click(rect));
        assert_eq!(ui.context.as_ref().unwrap().target, "tab-b");
        key_event(&mut ui, KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE));
        assert!(ui.context.is_none());
        key_event(&mut ui, KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE));
        assert_eq!(ui.context.as_ref().unwrap().target, "tab-b");
        ui.context = None;
        let result = hotkey_bar::activate(&mut ui, "map");
        assert!(matches!(result, Step::Continue));
        assert_eq!(ui.view, View::Desk);
        assert_eq!(ui.selected_terminal().as_deref(), Some("pane-b"));
        let Step::Send(request) = hotkey_bar::activate(&mut ui, "checkpoint") else {
            panic!("checkpoint request")
        };
        assert_eq!(request["node"], "pane-b");
        assert_eq!(request["action"], "checkpoint.quick");
        ui.hide_keys = true;
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let rect = ui
            .quick_hits
            .iter()
            .find(|(_, id)| id == "bar:hide")
            .unwrap()
            .0;
        mouse_event(&mut ui, click(rect));
        assert!(!ui.hide_keys);
        ui.dialog = Some(Dialog {
            mode: "choose".into(),
            ..Dialog::default()
        });
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let rect = ui
            .quick_hits
            .iter()
            .find(|(_, id)| id == "bar:enter")
            .unwrap()
            .0;
        let key = hotkey_bar::key_for_click(&ui, click(rect)).unwrap();
        assert_eq!(key.code, KeyCode::Enter);
        assert!(
            ui.dialog.is_some(),
            "a dialog click must follow the backend-aware keyboard path"
        );
    }
    #[test]
    fn map_toolbar_routes_shell_actions_to_its_half_and_returns_to_tree() {
        let mut ui = scope_tree();
        ui.set_view(View::Map);
        map::choose(&mut ui, "pane-b");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(180, 44)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let hits = ui.map.toolbar_hits.clone();
        assert!(hits.iter().any(|(_, a, _)| a == "shell"));
        let click = |r: ratatui::layout::Rect| MouseEvent {
            kind: MouseEventKind::Down(event::MouseButton::Left),
            column: r.x,
            row: r.y,
            modifiers: KeyModifiers::NONE,
        };
        let (r, _, _) = hits.iter().find(|(_, a, _)| a == "shell").unwrap();
        let Step::Send(request) = mouse_event(&mut ui, click(*r)) else {
            panic!("shell must route to backend")
        };
        assert_eq!(request["node"], "pane-b");
        assert_eq!(request["action"], "terminal.shell-below");
        let (r, _, _) = hits.iter().find(|(_, a, _)| a == "tree").unwrap();
        mouse_event(&mut ui, click(*r));
        assert_eq!(ui.view, View::Tree);
        assert_eq!(ui.selected_terminal().as_deref(), Some("pane-b"));
        assert!(ui.map.toolbar_hits.is_empty());
    }
    #[test]
    fn delayed_action_reply_keeps_a_newer_command_search_and_selection() {
        let mut ui = Ui {
            page: COMMANDS,
            busy: true,
            view: View::Cube,
            snapshot: initial_snapshot(),
            ..Ui::default()
        };
        ui.begin_request(true, ui.navigation_revision);
        key_event(
            &mut ui,
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
        );
        for character in "Terminals and discovery".chars() {
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE),
            );
        }
        let selected = ui.selected_row().unwrap().id;
        let mut reply = Snapshot {
            page: 6,
            focus: "old focus".into(),
            message: "Previous action completed".into(),
            warnings: 2,
            ..Snapshot::default()
        };
        reply.workspace.apply.mode = "focus".into();
        reply.workspace.apply.selected = "old terminal".into();
        reply
            .workspace
            .apply
            .switches
            .insert("keys".into(), json!("off"));
        reply.ui_settings.colors = false;
        apply_state(&mut ui, reply);
        assert_eq!(
            ui.page, COMMANDS,
            "an older action reply replaced newer navigation"
        );
        assert_eq!(ui.filter, "Terminals and discovery");
        assert!(ui.searching);
        assert_eq!(ui.selected_row().unwrap().id, selected);
        assert_eq!(ui.view, View::Cube);
        assert_eq!(ui.snapshot.warnings, 2);
        assert_eq!(ui.status, "Previous action completed");
        assert!(!ui.settings.colors && ui.hide_keys);
        assert!(!ui.busy && !ui.action_pending);
        assert!(ui.request_navigation_revision.is_none());
    }
    #[test]
    fn enter_during_a_pending_action_keeps_search_and_never_defers_activation() {
        let mut ui = Ui {
            busy: true,
            snapshot: initial_snapshot(),
            ..Ui::default()
        };
        ui.begin_request(true, ui.navigation_revision);
        key_event(
            &mut ui,
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
        );
        for character in "Discovery warnings".chars() {
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE),
            );
        }
        for _ in 0..2 {
            assert!(matches!(
                key_event(&mut ui, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                Step::Continue
            ));
            assert!(ui.action_pending && ui.busy && ui.searching);
            assert_eq!(ui.filter, "Discovery warnings");
            assert_eq!(ui.status, ACTION_WAIT);
        }
        apply_state(
            &mut ui,
            Snapshot {
                page: 6,
                ..Snapshot::default()
            },
        );
        assert!(ui.dialog.is_none() && ui.searching && !ui.action_pending);
        assert!(matches!(
            key_event(&mut ui, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            Step::Continue
        ));
        let Step::Send(request) =
            key_event(&mut ui, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        else {
            panic!("explicit action after completion was lost")
        };
        assert_eq!(request["action"], "action:activity.discovery");
    }
    #[test]
    fn unchanged_navigation_follows_action_page_but_refresh_never_moves_page() {
        for action in [false, true] {
            let mut ui = Ui {
                page: COMMANDS,
                busy: true,
                snapshot: initial_snapshot(),
                ..Ui::default()
            };
            ui.begin_request(action, ui.navigation_revision);
            let mut reply = Snapshot {
                page: 5,
                ..Snapshot::default()
            };
            reply.workspace.apply.mode = "tiles".into();
            apply_state(&mut ui, reply);
            assert_eq!(ui.page, if action { 5 } else { COMMANDS });
            assert_eq!(ui.view, View::Desk);
            assert!(!ui.action_pending && !ui.busy);
        }
    }
    #[test]
    fn initial_inventory_restore_does_not_erase_a_new_search() {
        let mut ui = Ui {
            page: WORKSPACES,
            busy: true,
            snapshot: initial_snapshot(),
            ..Ui::default()
        };
        ui.begin_request(false, ui.navigation_revision);
        key_event(
            &mut ui,
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL),
        );
        for character in "Instance settings".chars() {
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE),
            );
        }
        let mut reply = Snapshot {
            page: WORKSPACES,
            focus: "saved node".into(),
            ..Snapshot::default()
        };
        reply.workspace.apply.mode = "focus".into();
        reply.workspace.apply.selected = "saved terminal".into();
        apply_state(&mut ui, reply);
        assert_eq!(ui.page, COMMANDS);
        assert!(ui.searching);
        assert_eq!(ui.filter, "Instance settings");
        assert_ne!(ui.view, View::Focus);
        assert_eq!(ui.selected_row().unwrap().id, "action:settings.instance");
    }
    #[test]
    fn late_replies_respect_inline_search_mouse_and_keyboard_browsing() {
        for mode in ["slash", "mouse", "arrow"] {
            let mut ui = Ui {
                page: COMMANDS,
                busy: true,
                snapshot: initial_snapshot(),
                ..Ui::default()
            };
            ui.begin_request(true, ui.navigation_revision);
            match mode {
                "mouse" => {
                    ui.search_area = Some(ratatui::layout::Rect::new(1, 1, 40, 1));
                    mouse_event(
                        &mut ui,
                        MouseEvent {
                            kind: MouseEventKind::Down(event::MouseButton::Left),
                            column: 2,
                            row: 1,
                            modifiers: KeyModifiers::NONE,
                        },
                    );
                }
                "slash" => {
                    key_event(
                        &mut ui,
                        KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE),
                    );
                }
                _ => {
                    key_event(&mut ui, KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
                }
            }
            if mode != "arrow" {
                for character in "Instance settings".chars() {
                    key_event(
                        &mut ui,
                        KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE),
                    );
                }
            }
            let selected = ui.selected_row().unwrap().id;
            let reply = Snapshot {
                page: if mode == "arrow" { 6 } else { COMMANDS },
                focus: "old focus".into(),
                ..Snapshot::default()
            };
            apply_state(&mut ui, reply);
            assert_eq!(ui.page, COMMANDS);
            assert_eq!(ui.selected_row().unwrap().id, selected);
            if mode != "arrow" {
                assert!(ui.searching);
                assert_eq!(ui.filter, "Instance settings");
            }
        }
    }
    #[cfg(unix)]
    #[test]
    fn queued_request_keeps_original_navigation_and_sends_only_the_wire_request() {
        let mut ui = Ui {
            page: COMMANDS,
            busy: true,
            snapshot: initial_snapshot(),
            ..Ui::default()
        };
        let queued = PendingRequest::new(
            &ui,
            json!({"op":"action","page":COMMANDS,"action":"action:activity.discovery"}),
        );
        ui.navigate(WORKSPACES);
        let mut child = std::process::Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = child.stdout.take().unwrap();
        let input = child.stdin.take().unwrap();
        let mut host = Host { child, input };
        queued.send(&mut ui, &mut host).unwrap();
        let wire = daedalus_tui::protocol::read_frame(&mut BufReader::new(output), 4096)
            .unwrap()
            .unwrap();
        assert_eq!(
            wire,
            json!({"version":2,"op":"action","page":COMMANDS,"action":"action:activity.discovery"})
        );
        assert!(ui.action_pending && ui.busy);
        apply_state(
            &mut ui,
            Snapshot {
                page: 6,
                ..Snapshot::default()
            },
        );
        assert_eq!(ui.page, WORKSPACES);
        assert!(!ui.action_pending && !ui.busy);
    }
    #[test]
    fn commands_can_be_selected_before_the_first_inventory_arrives() {
        let mut ui = Ui {
            busy: true,
            snapshot: initial_snapshot(),
            ..Ui::default()
        };
        assert!(matches!(
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL)
            ),
            Step::Continue
        ));
        for character in "Terminals and discovery".chars() {
            assert!(matches!(
                key_event(
                    &mut ui,
                    KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE)
                ),
                Step::Continue
            ));
        }
        assert!(matches!(
            key_event(&mut ui, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            Step::Continue
        ));
        let Step::Send(request) =
            key_event(&mut ui, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
        else {
            panic!("early command was lost")
        };
        assert_eq!(request["action"], "action:settings.runtime");
        assert!(ui.busy); // The main loop queues it until the refresh completes.
        ui.update(Snapshot::default());
        assert_eq!(ui.selected_row().unwrap().id, "action:settings.runtime");
    }
    #[test]
    fn command_search_and_quit_work_while_a_filter_is_active() {
        let mut ui = Ui {
            page: WORKSPACES,
            searching: true,
            filter: "old query".into(),
            ..Ui::default()
        };
        assert!(matches!(
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL)
            ),
            Step::Continue
        ));
        assert_eq!(ui.page, COMMANDS);
        assert!(ui.searching);
        assert!(ui.filter.is_empty());
        assert!(matches!(
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
            ),
            Step::Quit
        ));
    }
    #[test]
    fn copy_refusal_shows_the_configured_limit_reason_and_keeps_the_selection() {
        let mut ui = Ui::default();
        ui.settings.clipboard_write_limit_bytes = 2;
        ui.previews
            .insert("a".into(), model::Preview::new("hello copy", ""));
        ui.selection = Some(("a".into(), (0, 0), (0, 9)));
        assert!(matches!(
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
            ),
            Step::Continue
        ));
        assert!(ui.status_error);
        assert!(ui.status.contains("configured clipboard copy limit"));
        assert!(ui.selection.is_some());
        ui.settings.clipboard_write_limit_bytes = 64;
        key_event(
            &mut ui,
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        );
        assert!(!ui.status_error);
        assert_eq!(
            ui.status,
            if cfg!(windows) {
                "Copied"
            } else {
                "Copy request sent to terminal"
            }
        );
    }
    #[test]
    fn ctrl_c_copies_selected_terminal_text_from_any_view() {
        let mut ui = Ui {
            page: WORKSPACES,
            ..Ui::default()
        };
        ui.previews
            .insert("a".into(), model::Preview::new("hello copy", ""));
        ui.selection = Some(("a".into(), (0, 0), (0, 9)));
        assert!(matches!(
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
            ),
            Step::Continue
        ));
        assert_eq!(
            ui.status,
            if cfg!(windows) {
                "Copied"
            } else {
                "Copy request sent to terminal"
            }
        );
    }
    #[test]
    fn clicking_search_focuses_the_query_without_opening_a_terminal() {
        let mut ui = Ui {
            page: WORKSPACES,
            search_area: Some(ratatui::layout::Rect::new(4, 2, 30, 1)),
            ..Ui::default()
        };
        let event = MouseEvent {
            kind: MouseEventKind::Down(event::MouseButton::Left),
            column: 6,
            row: 2,
            modifiers: KeyModifiers::NONE,
        };
        assert!(matches!(mouse_event(&mut ui, event), Step::Continue));
        assert!(ui.searching);
        assert!(!ui.action_pending);
        key_event(
            &mut ui,
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
        );
        assert_eq!(ui.filter, "a");
    }
    #[test]
    fn options_tab_navigation_never_opens_an_action_with_an_arrow() {
        let mut ui = Ui::default();
        open_options(&mut ui);
        options_key(&mut ui, KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert!(ui.options.is_some());
        assert_eq!(ui.page, OVERVIEW);
        options_key(
            &mut ui,
            KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT),
        );
        assert_eq!(ui.options.as_ref().unwrap().selected, Item::ALL.len() - 1);
        options_key(&mut ui, KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        assert!(!ui.updates_requested);
        options_key(&mut ui, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(ui.updates_requested);
    }
    #[test]
    fn details_scroll_does_not_move_or_activate_the_selected_action() {
        let mut ui = Ui::default();
        ui.settings.details_page_rows = 6;
        ui.settings.mouse_scroll_rows = 2;
        ui.detail_view.area = Some(ratatui::layout::Rect::new(80, 4, 40, 20));
        ui.detail_view.max_scroll = 25;
        let selected = ui.selected;
        assert!(matches!(
            key_event(&mut ui, KeyEvent::new(KeyCode::PageDown, KeyModifiers::ALT)),
            Step::Continue
        ));
        assert_eq!(ui.detail_view.scroll, 6);
        let event = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 82,
            row: 8,
            modifiers: KeyModifiers::NONE,
        };
        assert!(matches!(mouse_event(&mut ui, event), Step::Continue));
        assert_eq!(ui.detail_view.scroll, 8);
        assert_eq!(ui.selected, selected);
        assert!(!ui.busy);
    }
    #[test]
    fn modal_mouse_selection_is_local_and_never_confirms_a_choice() {
        let mut ui = Ui {
            dialog: Some(Dialog {
                mode: "choose".into(),
                options: vec![
                    (
                        "cancel".into(),
                        "Cancel".into(),
                        "Keep current values".into(),
                    ),
                    ("yes".into(), "Apply".into(), "Use reviewed values".into()),
                ],
                ..Dialog::default()
            }),
            ..Ui::default()
        };
        ui.dialog_hits
            .push((ratatui::layout::Rect::new(8, 5, 30, 2), 1));
        dialog_mouse(
            &mut ui,
            MouseEvent {
                kind: MouseEventKind::Down(event::MouseButton::Left),
                column: 10,
                row: 5,
                modifiers: KeyModifiers::NONE,
            },
        );
        assert_eq!(ui.dialog.as_ref().unwrap().selected, 1);
        assert!(!ui.busy && !ui.action_pending);
        ui.binding_search = Some(String::new());
        dialog_mouse(
            &mut ui,
            MouseEvent {
                kind: MouseEventKind::ScrollUp,
                column: 10,
                row: 5,
                modifiers: KeyModifiers::NONE,
            },
        );
        assert_eq!(
            ui.dialog.as_ref().unwrap().selected,
            1,
            "the help overlay owns input"
        );
    }
    #[test]
    fn shortcut_paste_is_bounded_and_does_not_modify_a_form_behind_it() {
        let mut ui = Ui {
            binding_search: Some(String::new()),
            dialog: Some(Dialog {
                mode: "input".into(),
                input: "unchanged".into(),
                ..Dialog::default()
            }),
            ..Ui::default()
        };
        paste(&mut ui, &"界\n".repeat(200));
        assert_eq!(ui.binding_search.as_ref().unwrap().chars().count(), 160);
        assert_eq!(ui.dialog.as_ref().unwrap().input, "unchanged");
    }
    use std::process::Command;
    #[test]
    fn saved_local_page_and_wheel_steps_clamp_without_activating_list_items() {
        let mut ui = Ui::default();
        ui.snapshot.sections = vec![model::Section {
            items: (0..20)
                .map(|i| model::Item {
                    id: format!("item-{i}"),
                    title: format!("Item {i:02}"),
                    ..model::Item::default()
                })
                .collect(),
            ..model::Section::default()
        }];
        ui.settings.list_page_rows = 4;
        ui.settings.mouse_scroll_rows = 2;
        ui.select(0, true);
        assert_eq!(ui.selected_row().unwrap().id, "item-0");
        assert!(press(&mut ui, KeyCode::PageDown).is_none());
        assert_eq!(ui.selected_row().unwrap().id, "item-4");
        let mut wheel = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        };
        assert!(matches!(mouse_event(&mut ui, wheel), Step::Continue));
        assert_eq!(ui.selected_row().unwrap().id, "item-6");
        ui.searching = true;
        ui.filter = "Item".into();
        assert!(press(&mut ui, KeyCode::PageDown).is_none());
        assert_eq!(ui.selected_row().unwrap().id, "item-10");
        ui.settings.list_page_rows = 1000;
        press(&mut ui, KeyCode::PageDown);
        assert_eq!(ui.selected_row().unwrap().id, "item-19");
        press(&mut ui, KeyCode::PageUp);
        assert_eq!(ui.selected_row().unwrap().id, "item-0");
        wheel.kind = MouseEventKind::ScrollUp;
        mouse_event(&mut ui, wheel);
        assert_eq!(ui.selected_row().unwrap().id, "item-0");
        ui.focus_tree_area = Some(ratatui::layout::Rect::new(0, 0, 10, 10));
        wheel.kind = MouseEventKind::ScrollDown;
        mouse_event(&mut ui, wheel);
        assert_eq!(ui.focus_tree_offset, 2);
        assert!(!ui.busy && !ui.action_pending);
    }
    #[test]
    fn saved_choice_and_options_steps_select_locally_and_dialog_page_keys_keep_the_choice() {
        let mut ui = Ui::default();
        ui.settings.choice_wheel_items = 3;
        ui.settings.options_page_items = 2;
        ui.settings.list_page_rows = 4;
        ui.settings.mouse_scroll_rows = 2;
        let mut wheel = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        };
        open_options(&mut ui);
        options_key(
            &mut ui,
            KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE),
        );
        assert_eq!(ui.options.as_ref().unwrap().selected, 2);
        options_mouse(&mut ui, wheel);
        assert_eq!(ui.options.as_ref().unwrap().selected, 5);
        ui.settings.choice_wheel_items = 1000;
        options_mouse(&mut ui, wheel);
        assert_eq!(ui.options.as_ref().unwrap().selected, Item::ALL.len() - 1);
        wheel.kind = MouseEventKind::ScrollUp;
        options_mouse(&mut ui, wheel);
        assert_eq!(ui.options.as_ref().unwrap().selected, 0);
        ui.options = None;
        ui.settings.choice_wheel_items = 3;
        ui.dialog = Some(Dialog {
            mode: "choose".into(),
            options: (0..8)
                .map(|i| (i.to_string(), format!("Choice {i}"), String::new()))
                .collect(),
            ..Dialog::default()
        });
        wheel.kind = MouseEventKind::ScrollDown;
        dialog_mouse(&mut ui, wheel);
        assert_eq!(ui.dialog.as_ref().unwrap().selected, 3);
        // This child supplies an inert cross-platform stdin; page movement must
        // leave the modal open without submitting a reply.
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let mut host = Host { child, input };
        for (code, scroll) in [(KeyCode::PageDown, 4), (KeyCode::PageUp, 0)] {
            let dialog = ui.dialog.take().unwrap();
            assert!(
                !dialog_key(
                    &mut ui,
                    dialog,
                    KeyEvent::new(code, KeyModifiers::NONE),
                    &mut host
                )
                .unwrap()
            );
            assert_eq!(ui.dialog.as_ref().unwrap().selected, 3);
            assert_eq!(ui.dialog.as_ref().unwrap().scroll, scroll);
        }
        ui.dialog.as_mut().unwrap().mode = "output".into();
        dialog_mouse(&mut ui, wheel);
        assert_eq!(ui.dialog.as_ref().unwrap().scroll, 2);
        ui.dialog.as_mut().unwrap().mode = "input".into();
        dialog_mouse(&mut ui, wheel);
        assert_eq!(ui.dialog.as_ref().unwrap().scroll, 2);
        assert!(!ui.busy && !ui.action_pending && !ui.updates_requested);
    }
    #[test]
    fn saved_query_limits_apply_to_typing_and_paste_without_truncating_existing_queries() {
        let mut ui = Ui {
            searching: true,
            ..Ui::default()
        };
        ui.settings.search_query_limit_chars = 7;
        ui.settings.shortcut_query_limit_chars = 5;
        paste(&mut ui, "界\né🙂abcdef");
        assert_eq!(ui.filter, "界é🙂abcd");
        press(&mut ui, KeyCode::Char('x'));
        assert_eq!(ui.filter, "界é🙂abcd");
        ui.settings.search_query_limit_chars = 3;
        paste(&mut ui, "more");
        assert_eq!(ui.filter, "界é🙂abcd");
        press(&mut ui, KeyCode::Backspace);
        assert_eq!(ui.filter, "界é🙂abc");
        ui.filter.clear();
        for c in "界é🙂xy".chars() {
            press(&mut ui, KeyCode::Char(c));
        }
        assert_eq!(ui.filter, "界é🙂");
        ui.binding_search = Some(String::new());
        paste(&mut ui, "界\né🙂abcd");
        assert_eq!(ui.binding_search.as_deref(), Some("界é🙂ab"));
        press(&mut ui, KeyCode::Char('x'));
        assert_eq!(ui.binding_search.as_deref(), Some("界é🙂ab"));
        ui.settings.shortcut_query_limit_chars = 2;
        paste(&mut ui, "more");
        assert_eq!(ui.binding_search.as_deref(), Some("界é🙂ab"));
        assert_eq!(ui.filter, "界é🙂");
        assert!(!ui.busy && !ui.action_pending);
    }
    fn press(ui: &mut Ui, code: KeyCode) -> Option<Value> {
        match key_event(ui, KeyEvent::new(code, KeyModifiers::NONE)) {
            Step::Send(value) => Some(value),
            _ => None,
        }
    }
    fn workspace() -> Ui {
        model::tests::tiles_fixture()
    }
    #[test]
    fn quick_switcher_opens_exact_result_and_empty_search_never_falls_back() {
        let mut ui = workspace();
        key_event(
            &mut ui,
            KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL),
        );
        assert!(ui.switching && ui.searching);
        assert_eq!(ui.view, View::Tree);
        let node = ui.selected_terminal().unwrap();
        let step = choose_switcher(&mut ui, None);
        assert!(
            matches!(step,Step::Send(ref v) if v["action"]=="terminal.watch" && v["node"]==node)
        );
        assert!(!ui.switching && !ui.searching);
        open_switcher(&mut ui);
        ui.filter = "no_such_window_123".into();
        assert!(matches!(choose_switcher(&mut ui, Some(0)), Step::Continue));
        assert!(ui.switching);
        key_event(&mut ui, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!ui.switching);
    }
    #[test]
    fn switcher_shortcut_uses_the_visible_filtered_result() {
        let mut ui = workspace();
        open_switcher(&mut ui);
        let expected = ui
            .rows()
            .into_iter()
            .find(|r| r.kind == Kind::Node)
            .unwrap()
            .id;
        let step = key_event(
            &mut ui,
            KeyEvent::new(KeyCode::Char('1'), KeyModifiers::ALT),
        );
        assert!(matches!(step,Step::Send(ref v) if v["node"]==expected));
        assert!(!ui.switching);
    }
    #[test]
    fn refreshing_keeps_the_page() {
        // r refreshes like the automatic refresh: it is no action, so its
        // answer never moves the page to where the backend last acted.
        let mut ui = workspace();
        ui.navigate(OVERVIEW);
        let request = press(&mut ui, KeyCode::Char('r')).expect("r refreshes");
        assert_eq!(request["op"], "refresh");
        assert!(!is_action(&request));
        assert_eq!(ui.page, OVERVIEW);
        assert!(is_action(
            &json!({"op":"action","page":OVERVIEW,"action":"setup"})
        ));
    }
    #[test]
    fn tab_follows_sidebar_groups_and_number_keys_keep_their_pages() {
        let mut ui = Ui::default();
        ui.navigate(3);
        press(&mut ui, KeyCode::Tab);
        assert_eq!(ui.page, 5);
        press(&mut ui, KeyCode::Tab);
        assert_eq!(ui.page, 4);
        press(&mut ui, KeyCode::BackTab);
        assert_eq!(ui.page, 5);
        press(&mut ui, KeyCode::Char('5'));
        assert_eq!(ui.page, 4);
        ui.navigate(0);
        press(&mut ui, KeyCode::BackTab);
        assert_eq!(ui.page, COMMANDS);
    }
    #[test]
    fn resize_keys_move_borders_within_limits() {
        let mut ui = workspace();
        ui.view = View::Tree;
        let before = ui.sizes;
        assert!(press(&mut ui, KeyCode::Char('<')).is_none());
        assert_eq!(ui.sizes.details, before.details + 5);
        assert!(ui.sizes_changed.is_some());
        assert!(ui.status.contains("Details"), "{}", ui.status);
        press(&mut ui, KeyCode::Char('+'));
        assert_eq!(ui.sizes.screen, before.screen + 5);
        for _ in 0..40 {
            press(&mut ui, KeyCode::Char('>'));
        }
        assert_eq!(ui.sizes.details, Split::Details.limits().0);
        // Alt and an arrow move the same borders the way the arrow points.
        key_event(&mut ui, KeyEvent::new(KeyCode::Left, KeyModifiers::ALT));
        assert_eq!(ui.sizes.details, Split::Details.limits().0 + 5);
        key_event(&mut ui, KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        assert_eq!(ui.sizes.screen, before.screen);
        // In Tiles, + and - size the tiles instead.
        ui.view = View::Tiles;
        press(&mut ui, KeyCode::Char('+'));
        assert_eq!(ui.sizes.tiles, 125);
        press(&mut ui, KeyCode::Char('='));
        assert_eq!(ui.sizes, Sizes::default());
        assert_eq!(
            view_state(&ui)["sizes"]["details"],
            Sizes::default().details
        );
        // Typing in search never resizes.
        ui.searching = true;
        press(&mut ui, KeyCode::Char('<'));
        assert_eq!(ui.sizes, Sizes::default());
        assert_eq!(ui.filter, "<");
    }
    #[test]
    fn the_sidebar_folds_to_a_rail_and_opens_at_its_width() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut ui = workspace();
        ui.view = View::Tree;
        ui.sizes.sidebar = 30;
        press(&mut ui, KeyCode::Char('\\'));
        assert_eq!(ui.sizes.sidebar, 0);
        assert!(ui.status.contains("folded"), "{}", ui.status);
        let mut terminal = Terminal::new(TestBackend::new(150, 40)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        // Every section is still one click away on the rail.
        assert_eq!(ui.nav_hits.len(), ui.page_count());
        assert!(ui.nav_hits.iter().all(|(r, _)| r.right() <= Sizes::RAIL));
        let (rect, page) = ui.nav_hits[5];
        let click = |column, row| MouseEvent {
            kind: MouseEventKind::Down(event::MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        mouse_event(&mut ui, click(rect.x + 1, rect.y));
        assert_eq!(ui.page, page);
        // » opens it again at the width it had.
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let (button, _) = ui
            .quick_hits
            .iter()
            .find(|(_, a)| a == "sidebar")
            .unwrap()
            .clone();
        mouse_event(&mut ui, click(button.x + 2, button.y));
        assert_eq!(ui.sizes.sidebar, 30);
        // « on the open sidebar folds it.
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let (button, _) = ui
            .quick_hits
            .iter()
            .find(|(_, a)| a == "sidebar")
            .unwrap()
            .clone();
        assert!(button.x > Sizes::RAIL);
        mouse_event(&mut ui, click(button.x + 1, button.y));
        assert_eq!(ui.sizes.sidebar, 0);
        // Dragging the rail's edge out opens it where the pointer is.
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let edge = *ui
            .handles
            .iter()
            .find(|h| h.split == Split::Sidebar)
            .unwrap();
        let at = |kind, column| MouseEvent {
            kind,
            column,
            row: 10,
            modifiers: KeyModifiers::NONE,
        };
        let left = event::MouseButton::Left;
        mouse_event(&mut ui, at(MouseEventKind::Down(left), edge.area.x));
        mouse_event(&mut ui, at(MouseEventKind::Drag(left), 27));
        mouse_event(&mut ui, at(MouseEventKind::Up(left), 27));
        assert_eq!(ui.sizes.sidebar, 28);
    }
    #[test]
    fn b_cycles_the_background_and_it_is_remembered_with_the_view() {
        let mut ui = workspace();
        ui.theme.backdrop = true;
        assert_eq!(view_state(&ui)["backdrop"], "glow");
        press(&mut ui, KeyCode::Char('b'));
        assert_eq!(ui.look, backdrop::Look::Art);
        assert_eq!(ui.status, "Background: artwork, faint · b changes it");
        assert!(ui.sizes_changed.is_some());
        press(&mut ui, KeyCode::Char('b'));
        press(&mut ui, KeyCode::Char('b'));
        assert_eq!(view_state(&ui)["backdrop"], "off");
        // Without true color there is nothing to change; the reason is shown.
        ui.theme.backdrop = false;
        press(&mut ui, KeyCode::Char('b'));
        assert_eq!(ui.look, backdrop::Look::Off);
        assert!(ui.status.contains("true color"), "{}", ui.status);
    }
    #[test]
    fn the_splash_waits_for_the_inventory_and_a_key_skips_it() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut ui = workspace();
        ui.theme.backdrop = true;
        let mut splash = Splash::new();
        // Shown long enough, but the inventory is not ready: it stays.
        splash.started = Instant::now() - Duration::from_secs_f32(Splash::MIN + 0.1);
        assert!(splash.advance(true));
        assert!(splash.leaving.is_none());
        splash.ready = Some(Instant::now());
        assert!(splash.advance(true), "it fades out first");
        assert!(splash.leaving.is_some());
        splash.leaving = Some(Instant::now() - Duration::from_secs_f32(Splash::LEAVE));
        assert!(!splash.advance(true));
        // The full-resolution picture keeps it up a little longer.
        let mut sharp = Splash::new();
        sharp.started = Instant::now() - Duration::from_secs_f32(Splash::MIN + 0.1);
        sharp.ready = Some(Instant::now());
        sharp.hires = Some(ratatui::layout::Rect::new(0, 0, 10, 5));
        assert!(sharp.advance(true) && sharp.leaving.is_none());
        sharp.started -= Duration::from_secs_f32(Splash::SHARP);
        assert!(sharp.advance(true) && sharp.leaving.is_some());
        // Ready at once: it still shows its minimum, unless motion is reduced.
        let mut quick = Splash::new();
        quick.ready = Some(Instant::now());
        assert!(quick.advance(true) && quick.leaving.is_none());
        // It never outstays its maximum, ready or not.
        let mut slow = Splash::new();
        slow.started = Instant::now() - Duration::from_secs_f32(Splash::MAX);
        slow.advance(true);
        assert!(slow.leaving.is_some());
        // While it shows, it covers the whole interface.
        ui.splash = Some(Splash::new());
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Discovering terminals and agents"));
        assert!(!text.contains("Desk"));
        // A key or a click skips it and is not passed on.
        let key = Event::Key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
        assert!(skips_splash(&key));
        assert!(!skips_splash(&Event::Resize(80, 24)));
        end_splash(&mut ui);
        assert!(ui.splash.is_none() && ui.paged_at.is_some());
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Desk"));
    }
    #[test]
    fn the_screensaver_waits_for_idle_time_and_any_input_wakes_it() {
        let mut ui = workspace();
        ui.theme.backdrop = true;
        ui.theme.screensaver = 30;
        let now = Instant::now();
        ui.saver.last_input = now - Duration::from_secs(29);
        assert!(!ui.saver.due(30, now));
        ui.saver.last_input = now - Duration::from_secs(31);
        assert!(ui.saver.due(30, now) && may_rest(&ui));
        assert!(!ui.saver.due(0, now), "0 never starts it");
        // Never over a running action, a search or the splash.
        ui.searching = true;
        assert!(!may_rest(&ui));
        ui.searching = false;
        ui.splash = Some(Splash::new());
        assert!(!may_rest(&ui));
        ui.splash = None;
        ui.action_pending = true;
        assert!(!may_rest(&ui));
        ui.action_pending = false;
        ui.saver.since = Some(now - Duration::from_secs(2));
        assert!(!ui.saver.due(30, now), "already showing");
        assert!(!previews_due(&ui));
        let backend = ratatui::backend::TestBackend::new(120, 40);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let screen: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains(" s  Disable screensaver  any key  Return "));
        assert!(!screen.contains("Workspaces"), "the interface is hidden");
        // Passive motion must not dismiss the artwork. A click wakes it.
        let moved = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            column: 3,
            row: 3,
            modifiers: KeyModifiers::NONE,
        });
        let page = ui.page;
        assert!(!saver_input(&mut ui, &moved));
        assert!(ui.saver.since.is_some());
        let release = Event::Key(KeyEvent::new_with_kind(
            KeyCode::Char('x'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        ));
        assert!(!saver_input(&mut ui, &release));
        assert!(ui.saver.since.is_some());
        let click = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(crossterm::event::MouseButton::Left),
            column: 3,
            row: 3,
            modifiers: KeyModifiers::NONE,
        });
        assert!(saver_input(&mut ui, &click));
        assert!(ui.saver.since.is_none() && ui.paged_at.is_some() && ui.page == page);
        assert!(ui.saver.enabled);
        // Once awake, input goes through again and keeps the wait fresh.
        assert!(!saver_input(&mut ui, &moved));
        assert!(!ui.saver.due(30, Instant::now()));
        // s on the screensaver wakes it and turns it off.
        ui.saver.since = Some(Instant::now());
        let s = Event::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
        assert!(saver_input(&mut ui, &s));
        assert!(!ui.saver.enabled && ui.saver.since.is_none());
        // A dialog wakes it too.
        ui.saver.since = Some(Instant::now());
        wake(&mut ui);
        assert!(ui.saver.since.is_none());
    }

    #[test]
    fn s_turns_the_screensaver_on_and_off_and_it_is_remembered() {
        let mut ui = workspace();
        ui.theme.backdrop = true;
        ui.theme.screensaver = 5;
        assert_eq!(view_state(&ui)["saver"], "on");
        // Its switch is always in sight on the status row.
        let backend = ratatui::backend::TestBackend::new(120, 40);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        let mut status_row = |ui: &mut Ui| {
            terminal.draw(|f| view::draw(f, ui)).unwrap();
            let buffer = terminal.backend().buffer();
            (0..buffer.area.width)
                .map(|x| buffer[(x, buffer.area.height - 2)].symbol().to_string())
                .collect::<String>()
        };
        assert!(status_row(&mut ui).contains(" s  Disable screensaver"));
        press(&mut ui, KeyCode::Char('s'));
        assert!(!ui.saver.enabled && ui.sizes_changed.is_some());
        assert_eq!(view_state(&ui)["saver"], "off");
        assert_eq!(ui.status, "Screensaver off · s turns it on");
        assert!(status_row(&mut ui).contains(" s  Enable screensaver"));
        press(&mut ui, KeyCode::Char('s'));
        assert_eq!(
            ui.status,
            "Screensaver on · starts after 5 s idle · s turns it off"
        );
        ui.theme.screensaver = 180;
        ui.saver.enabled = false;
        press(&mut ui, KeyCode::Char('s'));
        assert!(ui.status.contains("after 3 min idle"));
        ui.theme.screensaver = 90;
        ui.saver.enabled = false;
        press(&mut ui, KeyCode::Char('s'));
        assert!(ui.status.contains("after 1 min 30 s"));
        ui.saver.enabled = false;
        ui.theme.backdrop = false;
        press(&mut ui, KeyCode::Char('s'));
        assert!(ui.status.contains("needs true color"));
        // While searching, s is typed, and the switch is not offered.
        ui.searching = true;
        assert!(!status_row(&mut ui).contains("screensaver"));
        press(&mut ui, KeyCode::Char('s'));
        assert!(ui.saver.enabled && ui.filter.ends_with('s'));
    }

    #[test]
    fn the_screensaver_is_glitch_art_even_where_kitty_graphics_work() {
        let mut ui = workspace();
        ui.theme.backdrop = true;
        ui.kitty = Some(graphics::Kitty { cell: (8.0, 24.0) });
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
        // Moments well inside a burst and well inside a calm stretch, after
        // the picture has faded in.
        let steady = |t: f32, on: bool| {
            (0..=10).all(|k| backdrop::glitching(t - 0.05 + k as f32 * 0.01) == on)
        };
        let moments: Vec<f32> = (130..3000).map(|n| n as f32 * 0.01).collect();
        let wild = moments.iter().copied().find(|&t| steady(t, true)).unwrap();
        let calm = moments.iter().copied().find(|&t| steady(t, false)).unwrap();
        let blocks = |terminal: &ratatui::Terminal<ratatui::backend::TestBackend>| {
            terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .filter(|cell| {
                    cell.symbol()
                        .chars()
                        .any(|c| ('\u{2580}'..='\u{259f}').contains(&c))
                })
                .count()
        };
        // A picture left by the splash is taken down once the screensaver runs.
        ui.kitty_shown = Some(ratatui::layout::Rect::new(21, 0, 117, 39));
        let mut out = Vec::new();
        let mut frames = Vec::new();
        for t in [calm, wild] {
            ui.saver.since = Some(Instant::now() - Duration::from_secs_f32(t));
            out.clear();
            terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
            show_picture(&mut ui, &mut out).unwrap();
            let written = String::from_utf8_lossy(&out);
            assert!(ui.kitty_shown.is_none(), "at {t} s");
            assert!(!written.contains("a=p") && !written.contains("a=t"));
            // The block picture with scanlines and color split fills the screen.
            assert!(blocks(&terminal) > 1000, "at {t} s");
            frames.push(terminal.backend().buffer().clone());
        }
        assert!(String::from_utf8_lossy(&out).is_empty() || ui.kitty_shown.is_none());
        assert_ne!(frames[0], frames[1], "A glitch burst changes the picture");
        // Reduced motion shows the still picture, still without the overlay.
        ui.theme.reduced_motion = true;
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        show_picture(&mut ui, &mut out).unwrap();
        assert!(ui.kitty_shown.is_none());
        assert!(blocks(&terminal) > 1000);
    }
    #[test]
    fn the_full_resolution_picture_follows_the_splash() {
        let mut ui = workspace();
        ui.theme.backdrop = true;
        ui.theme.splash = true;
        ui.kitty = Some(graphics::Kitty { cell: (10.0, 20.0) });
        let mut splash = Splash::new();
        splash.started = Instant::now() - Duration::from_secs_f32(0.2);
        ui.splash = Some(splash);
        let backend = ratatui::backend::TestBackend::new(120, 40);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        let mut out = Vec::new();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        show_picture(&mut ui, &mut out).unwrap();
        assert!(out.is_empty(), "not while the light spreads");
        ui.splash.as_mut().unwrap().started = Instant::now() - Duration::from_secs_f32(1.2);
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        show_picture(&mut ui, &mut out).unwrap();
        let shown = ui.kitty_shown.expect("placed");
        // Square in pixels over the block picture: 68 columns of 10 by 34 rows of 20.
        assert_eq!(shown, ratatui::layout::Rect::new(26, 1, 68, 34));
        assert!(String::from_utf8_lossy(&out).contains("a=p,i=7183"));
        out.clear();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        show_picture(&mut ui, &mut out).unwrap();
        assert!(out.is_empty(), "placed once");
        end_splash(&mut ui);
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        show_picture(&mut ui, &mut out).unwrap();
        assert!(String::from_utf8_lossy(&out).contains("a=d,d=i,i=7183"));
        assert!(ui.kitty_shown.is_none());
        // Without kitty graphics nothing is ever written.
        ui.kitty = None;
        ui.splash = Some(Splash::new());
        ui.splash.as_mut().unwrap().started = Instant::now() - Duration::from_secs(2);
        out.clear();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        show_picture(&mut ui, &mut out).unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn borders_drag_like_pane_borders_and_a_double_click_resets() {
        use ratatui::{Terminal, backend::TestBackend};
        let mut ui = workspace();
        ui.view = View::Tree;
        let mut terminal = Terminal::new(TestBackend::new(150, 40)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let border = |ui: &Ui| {
            *ui.handles
                .iter()
                .find(|h| h.split == Split::Details)
                .expect("Details border")
        };
        let at = |kind, column, row| MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let left = event::MouseButton::Left;
        let (x, y) = (border(&ui).area.x, border(&ui).area.y + 5);
        mouse_event(&mut ui, at(MouseEventKind::Moved, x, y));
        assert_eq!(ui.hovered, Some(Split::Details));
        mouse_event(&mut ui, at(MouseEventKind::Down(left), x, y));
        assert!(ui.dragging.is_some());
        mouse_event(&mut ui, at(MouseEventKind::Drag(left), x - 20, y));
        assert!(ui.sizes.details > Sizes::default().details);
        // The panel's left border follows the pointer.
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let edge = i32::from(border(&ui).area.x) + 1;
        assert!(
            (edge - i32::from(x - 20)).abs() <= 1,
            "{edge} vs {}",
            x - 20
        );
        mouse_event(&mut ui, at(MouseEventKind::Up(left), x - 20, y));
        assert!(ui.dragging.is_none());
        assert!(ui.sizes_changed.is_some());
        // Two quick clicks on the border put it back.
        let x = border(&ui).area.x;
        mouse_event(&mut ui, at(MouseEventKind::Down(left), x, y));
        mouse_event(&mut ui, at(MouseEventKind::Up(left), x, y));
        mouse_event(&mut ui, at(MouseEventKind::Down(left), x, y));
        assert_eq!(ui.sizes.details, Sizes::default().details);
        assert!(ui.dragging.is_none());
    }
    #[test]
    fn cube_resize_keys_and_drag_keep_selection_and_layout() {
        let mut ui = workspace();
        ui.view = View::Cube;
        ui.reveal("a");
        let selected = ui.selected_terminal();
        let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
        key_event(&mut ui, key('>'));
        key_event(&mut ui, key('+'));
        assert_eq!((ui.sizes.cube_width, ui.sizes.cube_height), (65, 55));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(180, 50)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let handle = *ui
            .handles
            .iter()
            .find(|h| h.split == Split::CubeWidth)
            .unwrap();
        let event = |kind, x| MouseEvent {
            kind,
            column: x,
            row: handle.area.y + 2,
            modifiers: KeyModifiers::NONE,
        };
        let left = event::MouseButton::Left;
        mouse_event(&mut ui, event(MouseEventKind::Down(left), handle.area.x));
        mouse_event(
            &mut ui,
            event(MouseEventKind::Drag(left), handle.area.x + 8),
        );
        mouse_event(&mut ui, event(MouseEventKind::Up(left), handle.area.x + 8));
        assert!(ui.sizes.cube_width > 65);
        assert_eq!(ui.view, View::Cube);
        assert_eq!(ui.selected_terminal(), selected);
        assert!(ui.sizes_changed.is_some());
        key_event(&mut ui, key('='));
        assert_eq!((ui.sizes.cube_width, ui.sizes.cube_height), (60, 50));
    }

    #[test]
    fn cube_single_click_attaches_and_small_faces_reject_input() {
        let mut ui = workspace();
        ui.set_view(View::Cube);
        ui.reveal("a");
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 40)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let (screen, _) = ui.pane_hits.iter().find(|(_, id)| id == "a").unwrap();
        let click = MouseEvent {
            kind: MouseEventKind::Down(event::MouseButton::Left),
            column: screen.x + 1,
            row: screen.y + 1,
            modifiers: KeyModifiers::NONE,
        };
        let Step::Send(request) = mouse_event(&mut ui, click) else {
            panic!("A single click attaches a readable face");
        };
        assert_eq!(request["action"], "terminal.attach");
        assert_eq!(request["node"], "a");

        let mut tiny = ratatui::Terminal::new(ratatui::backend::TestBackend::new(30, 10)).unwrap();
        tiny.draw(|f| view::draw(f, &mut ui)).unwrap();
        assert!(ui.pane_hits.is_empty());
        assert!(matches!(
            quick_action(&mut ui, "terminal.attach"),
            Step::Continue
        ));
        assert!(ui.status.contains("too small"));
        assert!(ui.embed.is_none());
        assert_eq!(ui.view, View::Cube);
    }

    #[test]
    fn cube_clicking_empty_space_detaches_without_changing_layout() {
        let mut ui = workspace();
        ui.set_view(View::Cube);
        ui.reveal("a");
        let plan = json!({
            "adapter":"herdr-session", "mode":"control", "node":"a",
            "argv": idle_stream_argv()
        });
        open_embed(&mut ui, &plan);
        assert!(ui.embed.is_some());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 40)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let face = ui.tile_hits[0].0;
        let blank = (0..40)
            .flat_map(|row| (0..140).map(move |column| (column, row)))
            .find(|&(column, row)| {
                let point = ratatui::layout::Position::new(column, row);
                !face.contains(point)
                    && !ui.tile_hits.iter().any(|(rect, _)| rect.contains(point))
                    && !ui.nav_hits.iter().any(|(rect, _)| rect.contains(point))
                    && !ui.side_hits.iter().any(|(rect, _)| rect.contains(point))
                    && !ui.view_hits.iter().any(|(rect, _)| rect.contains(point))
                    && !ui.quick_hits.iter().any(|(rect, _)| rect.contains(point))
                    && !ui.list_hits.iter().any(|(rect, _)| rect.contains(point))
                    && !ui.handles.iter().any(|handle| handle.area.contains(point))
            })
            .unwrap();
        let click = MouseEvent {
            kind: MouseEventKind::Down(event::MouseButton::Left),
            column: blank.0,
            row: blank.1,
            modifiers: KeyModifiers::NONE,
        };
        assert!(matches!(mouse_event(&mut ui, click), Step::Continue));
        assert!(ui.embed.is_none());
        assert_eq!(ui.view, View::Cube);
        assert!(ui.status.contains("Detached"));
    }

    #[test]
    fn cube_alt_arrows_switch_workspaces_and_front_terminals_independently() {
        let mut ui = workspace();
        ui.snapshot.workspace.pins.clear();
        ui.snapshot.tree.push(model::Node {
            id: "ws-a".into(),
            kind: "workspace".into(),
            label: "Alpha".into(),
            ..model::Node::default()
        });
        ui.snapshot.tree.push(model::Node {
            id: "ws-b".into(),
            kind: "workspace".into(),
            label: "Beta".into(),
            ..model::Node::default()
        });
        for node in &mut ui.snapshot.tree {
            if node.tile.is_some() {
                node.parent = "ws-a".into();
            }
        }
        let mut node = ui
            .snapshot
            .tree
            .iter()
            .find(|n| n.tile.is_some())
            .unwrap()
            .clone();
        node.id = "other-workspace-terminal".into();
        node.parent = "ws-b".into();
        ui.snapshot.tree.push(node);
        ui.set_view(View::Cube);
        let groups = view::cube_groups(&ui, &ui.tiles());
        ui.select_tile(groups[0][0]);
        let original = ui.selected_terminal().unwrap();
        let alt = |code| KeyEvent::new(code, KeyModifiers::ALT);
        assert!(matches!(
            key_event(&mut ui, alt(KeyCode::Right)),
            Step::Continue
        ));
        assert_eq!(ui.cube_anchor.as_deref(), Some(original.as_str()));
        assert!(groups[0].contains(&ui.tile));
        let remembered_front = ui.selected_terminal().unwrap();
        assert!(matches!(
            key_event(&mut ui, alt(KeyCode::Down)),
            Step::Continue
        ));
        assert_eq!(ui.tile, groups[1][0]);
        assert!(ui.cube_anchor.is_none());
        cube_key(&mut ui, KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(
            ui.tile, groups[1][0],
            "rotation stays inside the single-terminal workspace"
        );
        key_event(&mut ui, alt(KeyCode::Down));
        assert!(groups[0].contains(&ui.tile), "workspace switching wraps");
        assert_eq!(ui.selected_terminal().unwrap(), remembered_front);
        assert_eq!(ui.cube_anchor.as_deref(), Some(original.as_str()));
        // A removed terminal cannot be restored from remembered state.
        key_event(&mut ui, alt(KeyCode::Down));
        ui.snapshot.tree.retain(|n| n.id != remembered_front);
        ui.reveal("other-workspace-terminal");
        key_event(&mut ui, alt(KeyCode::Up));
        assert_ne!(ui.selected_terminal().unwrap(), remembered_front);
        assert!(ui.terminal_node(&ui.selected_terminal().unwrap()).is_some());
    }
    #[test]
    fn cube_rotates_wraps_and_focus_returns_to_the_selected_face() {
        let mut ui = workspace();
        ui.set_view(View::Cube);
        ui.select_tile(0);
        let count = ui.tiles().len();
        assert!(count >= 2);
        assert!(press(&mut ui, KeyCode::Left).is_none());
        assert_eq!(ui.tile, count - 1);
        assert!(press(&mut ui, KeyCode::Right).is_none());
        assert_eq!(ui.tile, 0);
        assert!(press(&mut ui, KeyCode::Down).is_none());
        assert_eq!(ui.tile, 2 % count);
        assert!(press(&mut ui, KeyCode::Up).is_none());
        assert_eq!(ui.tile, 0);
        let id = ui.selected_terminal().unwrap();
        let request = press(&mut ui, KeyCode::Char('z')).unwrap();
        assert_eq!(request["node"], id);
        assert_eq!(ui.view, View::Focus);
        assert!(press(&mut ui, KeyCode::Esc).is_none());
        assert_eq!(ui.view, View::Cube);
        assert_eq!(ui.selected_terminal().unwrap(), id);
        let mode: daedalus_tui::core::layouts::ViewMode =
            serde_json::from_value(view_state(&ui)["mode"].clone()).unwrap();
        assert_eq!(mode, daedalus_tui::core::layouts::ViewMode::Cube);
    }
    #[test]
    fn desk_tree_cycle_and_fullscreen_preserve_the_exact_terminal() {
        let mut ui = workspace();
        assert!(ui.select_id("a"));
        assert!(press(&mut ui, KeyCode::Char(']')).is_none());
        assert_eq!(ui.view, View::Desk);
        let request = press(&mut ui, KeyCode::Char('z')).unwrap();
        assert_eq!(ui.fullscreen_from, Some(View::Desk));
        assert_eq!(request["action"], "terminal.watch");
        assert_eq!(request["node"], "a");
        assert_eq!(request["view"]["mode"], "tree");
        assert!(press(&mut ui, KeyCode::Esc).is_none());
        assert_eq!(ui.view, View::Desk);
        assert_eq!(ui.selected_terminal().as_deref(), Some("a"));
        assert!(press(&mut ui, KeyCode::Char('[')).is_none());
        assert_eq!(ui.view, View::Tree);
        assert_eq!(ui.selected_row().unwrap().id, "a");
    }
    #[test]
    fn o_switches_the_order_keeps_the_selection_and_is_remembered() {
        let mut ui = workspace();
        ui.view = View::Wall;
        ui.snapshot.tree[1].active_at = 50.0;
        ui.snapshot.tree[2].active_at = 10.0;
        ui.snapshot.workspace.pins.clear();
        assert_eq!(ui.tiles()[0].id, "a");
        ui.select_tile(1);
        assert!(press(&mut ui, KeyCode::Char('o')).is_none());
        assert_eq!(ui.order, Order::Layout);
        assert_eq!(
            ui.tiles()[ui.tile].id,
            "b",
            "the same terminal stays selected"
        );
        assert!(ui.status.contains("Layout order"), "{}", ui.status);
        assert!(ui.sizes_changed.is_some());
        assert_eq!(view_state(&ui)["order"], "layout");
        assert_eq!(view_state(&ui)["mode"], "wall");
        assert!(press(&mut ui, KeyCode::Char('[')).is_none());
        assert_eq!(ui.view, View::Desk);
        assert!(press(&mut ui, KeyCode::Char(']')).is_none());
        assert_eq!(ui.view, View::Cube);
        assert!(press(&mut ui, KeyCode::Char(']')).is_none());
        assert_eq!(ui.view, View::Tree);
    }
    #[test]
    fn arrows_clicks_and_z_move_around_a_split_tab_in_focus() {
        let mut ui = workspace();
        model::tests::split(&mut ui);
        ui.view = View::Focus;
        ui.previous = View::Tiles;
        ui.focus_target = "a".into();
        let request = press(&mut ui, KeyCode::Right).unwrap();
        assert_eq!(
            (request["action"].as_str(), request["node"].as_str()),
            (Some("terminal.watch"), Some("b")),
            "the neighbor opens read-only"
        );
        assert_eq!(ui.focus_target, "b");
        assert!(press(&mut ui, KeyCode::Right).is_none());
        assert!(ui.status.contains("No terminal that way"), "{}", ui.status);
        // Z shows one terminal alone, then the whole tab again.
        press(&mut ui, KeyCode::Char('Z'));
        assert!(ui.zoomed);
        press(&mut ui, KeyCode::Char('Z'));
        assert!(!ui.zoomed);
        // A click on another terminal of the tab moves Focus there.
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 40)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let (rect, id) = ui
            .pane_hits
            .iter()
            .find(|(_, id)| id == "a")
            .cloned()
            .unwrap();
        let left = event::MouseButton::Left;
        let step = mouse_event(
            &mut ui,
            MouseEvent {
                kind: MouseEventKind::Down(left),
                column: rect.x + 2,
                row: rect.y + 2,
                modifiers: KeyModifiers::NONE,
            },
        );
        assert!(matches!(step, Step::Send(_)));
        assert_eq!(ui.focus_target, id);
        // A terminal alone in its tab has nowhere to go.
        ui.snapshot.tree[0].layout = None;
        assert!(press(&mut ui, KeyCode::Left).is_none());
        assert!(ui.status.contains("alone"), "{}", ui.status);
    }
    #[test]
    fn quick_keys_target_one_terminal_and_never_a_missing_pin() {
        let mut ui = workspace();
        ui.view = View::Tiles;
        ui.select_tile(0);
        let request = press(&mut ui, KeyCode::Char('a')).unwrap();
        assert_eq!(
            (request["action"].as_str(), request["node"].as_str()),
            (Some("terminal.attach"), Some("b"))
        );
        ui.select_tile(1);
        assert!(press(&mut ui, KeyCode::Char('a')).is_none());
        assert!(ui.status_error);
        let forget = press(&mut ui, KeyCode::Char('u')).unwrap();
        assert_eq!(forget["action"], "unpin:k");
        assert!(forget.get("node").is_none());
        ui.select_tile(2);
        assert!(
            press(&mut ui, KeyCode::Char('u')).is_none(),
            "u only forgets missing pins"
        );
        let more = press(&mut ui, KeyCode::Char('m')).unwrap();
        assert_eq!(
            (more["action"].as_str(), more["node"].as_str()),
            (Some("a"), Some("a"))
        );
        // Group rows in Tree have no quick actions.
        ui.view = View::Tree;
        assert!(ui.select_id("server"));
        assert!(press(&mut ui, KeyCode::Char('p')).is_none());
    }
    #[test]
    fn leaving_workspaces_closes_focus() {
        let mut ui = workspace();
        ui.view = View::Tiles;
        ui.select_tile(2);
        press(&mut ui, KeyCode::Char('z'));
        assert_eq!(ui.view, View::Focus);
        press(&mut ui, KeyCode::Tab);
        assert_ne!(ui.page, WORKSPACES);
        assert_eq!(ui.view, View::Tiles);
        assert!(ui.embed.is_none());
    }
    #[cfg(unix)]
    #[test]
    fn attach_response_releases_action_and_loads_neighbor_without_state_reply() {
        let mut ui = workspace();
        ui.busy = true;
        ui.action_pending = true;
        let plan = json!({
            "adapter":"herdr-session", "mode":"observe", "node":"a",
            "argv":[crate::test_support::path("/bin/sh"), "-c", "printf '%s\n' '{\"type\":\"terminal.frame\",\"width\":80,\"height\":24,\"full\":true,\"bytes\":\"bmVpZ2hib3I=\"}'; read line"]
        });
        open_embed(&mut ui, &plan);
        assert!(
            !ui.busy && !ui.action_pending,
            "Attach is the completed backend response; no state frame follows"
        );
        assert_eq!(ui.view, View::Desk);
        ui.preview_targets = vec!["b".into()];
        assert!(
            previews_due(&ui),
            "Neighbor previews must resume while attached"
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        let embed = ui.embed.as_mut().unwrap();
        while !embed.live() && Instant::now() < deadline {
            embed.pump();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(embed.live());
        assert!(embed.parser.screen().contents().contains("neighbor"));
        let step = focus_pane(&mut ui, "b");
        assert!(
            matches!(step, Step::Send(_)),
            "Another pane remains selectable"
        );
        assert!(!ui.busy && !ui.action_pending);
    }

    #[cfg(unix)]
    #[test]
    fn live_input_keeps_each_layout_and_detaches_before_selection_changes() {
        for layout in [View::Desk, View::Cube, View::Tiles, View::Wall, View::Focus] {
            let mut ui = workspace();
            ui.snapshot.workspace.pins.clear();
            ui.view = layout;
            ui.reveal("a");
            let plan = json!({
                "adapter":"herdr-session", "mode":"control", "node":"a",
                "argv":[crate::test_support::path("/bin/sh"), "-c", "printf '%s\n' '{\"type\":\"terminal.frame\",\"width\":80,\"height\":24,\"full\":true,\"bytes\":\"SU5MSU5F\"}'; while read line; do :; done"]
            });
            open_embed(&mut ui, &plan);
            let deadline = Instant::now() + Duration::from_secs(2);
            while !ui.embed.as_ref().unwrap().live() && Instant::now() < deadline {
                ui.embed.as_mut().unwrap().pump();
                thread::sleep(Duration::from_millis(5));
            }
            assert!(ui.embed.as_ref().unwrap().live());
            assert_eq!(ui.view, layout);
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(180, 50)).unwrap();
            terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
            let screen = ui
                .inline_screen
                .expect("a visible input screen in every layout");
            let text: String = terminal
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|c| c.symbol())
                .collect();
            assert!(text.contains("INLINE"), "{layout:?}");
            assert!(
                ui.quick_hits
                    .iter()
                    .any(|(_, action)| action == "bar:actions")
            );
            ui.hide_keys = true;
            terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
            let rect = ui
                .quick_hits
                .iter()
                .find(|(_, id)| id == "bar:hide")
                .unwrap()
                .0;
            mouse_event(
                &mut ui,
                MouseEvent {
                    kind: MouseEventKind::Down(event::MouseButton::Left),
                    column: rect.x,
                    row: rect.y,
                    modifiers: KeyModifiers::NONE,
                },
            );
            assert!(!ui.hide_keys);
            assert!(
                ui.embed.is_some(),
                "showing controls cannot send input or detach"
            );
            terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL),
            );
            let Step::Send(route) = key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE),
            ) else {
                panic!("Telegram shortcut must open the selected pane's chat picker")
            };
            assert_eq!(route["action"], "telegram.route");
            assert_eq!(route["node"], "a");
            assert_eq!(ui.view, layout);
            assert!(ui.embed.is_some());
            if layout.grid() {
                assert!(
                    ui.tile_hits
                        .iter()
                        .any(|(rect, index)| *index == ui.tile
                            && rect.contains(screen.as_position()))
                        || layout == View::Wall
                        || (layout == View::Desk && ui.pane_hits.iter().any(|(rect, id)| id == "a" && rect.contains(screen.as_position())))
                );
                assert!(!text.contains("Whole tab"));
                assert!(!ui.preview_targets.iter().any(|id| id == "a"));
            }
            if layout == View::Cube {
                key_event(
                    &mut ui,
                    KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL),
                );
                key_event(
                    &mut ui,
                    KeyEvent::new(KeyCode::Char('>'), KeyModifiers::NONE),
                );
                assert_eq!(ui.sizes.cube_width, 65);
                assert!(ui.embed.is_some());
                assert!(ui.inline_screen.is_none());
                terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
                assert!(ui.inline_screen.unwrap().width > screen.width);
            }
            // q is input, never an accidental application exit while controlling.
            assert!(matches!(
                key_event(
                    &mut ui,
                    KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)
                ),
                Step::Continue
            ));
            assert!(ui.embed.is_some());
            // Shrinking the outer terminal must revoke the previously visible region.
            let mut tiny =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(30, 10)).unwrap();
            tiny.draw(|f| view::draw(f, &mut ui)).unwrap();
            assert!(ui.inline_screen.is_none());
            assert!(ui.embed.as_ref().unwrap().origin.is_none());
            assert!(matches!(
                key_event(
                    &mut ui,
                    KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)
                ),
                Step::Continue
            ));
            assert!(ui.status.contains("paused"));
            paste(&mut ui, "do not submit\n");
            assert!(ui.status.contains("Paste paused"));
            ui.dialog = Some(Dialog {
                mode: "input".into(),
                secret: true,
                ..Dialog::default()
            });
            paste(&mut ui, "123:fixture_value\r\n");
            assert_eq!(ui.dialog.as_ref().unwrap().input, "123:fixture_value");
            assert!(ui.embed.is_some());
            if layout.grid() {
                // A hidden input surface must not trap ordinary navigation.
                let next = if layout == View::Desk {
                    KeyCode::PageDown
                } else {
                    KeyCode::Right
                };
                key_event(&mut ui, KeyEvent::new(next, KeyModifiers::NONE));
                assert!(ui.embed.is_none(), "{layout:?} must release hidden input");
                assert_eq!(ui.selected_terminal().as_deref(), Some("b"), "{layout:?}");
                assert_eq!(ui.view, layout);
                ui.reveal("a");
                open_embed(&mut ui, &plan);
                key_event(&mut ui, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
                assert!(
                    ui.embed.is_none(),
                    "Esc cancels input even before the stream connects"
                );
                open_embed(&mut ui, &plan);
            }
            // Detach remains usable even when no screen can be rendered.
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL),
            );
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
            );
            assert!(ui.embed.is_none());
            if layout.grid() {
                assert_eq!(ui.view, layout);
            }
            assert_eq!(ui.selected_terminal().as_deref(), Some("a"));
            if layout.grid() {
                open_embed(&mut ui, &plan);
                ui.reveal("b");
                assert!(ui.embed.is_none(), "Changing selection releases old input");
                assert_eq!(ui.view, layout);
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn inline_connecting_keys_cannot_trigger_actions_or_leave_the_layout() {
        let mut ui = workspace();
        ui.view = View::Cube;
        let plan = json!({"adapter":"herdr-session", "mode":"control", "node":"a",
            "argv":[crate::test_support::path("/bin/sh"), "-c", "read line"]});
        #[cfg(unix)]
        {
            open_embed(&mut ui, &plan);
            for code in [KeyCode::Char('q'), KeyCode::Char('a'), KeyCode::Tab] {
                assert!(matches!(
                    key_event(&mut ui, KeyEvent::new(code, KeyModifiers::NONE)),
                    Step::Continue
                ));
                assert_eq!(ui.view, View::Cube);
                assert_eq!(ui.page, WORKSPACES);
                assert!(ui.embed.is_some());
            }
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL),
            );
            key_event(
                &mut ui,
                KeyEvent::new(KeyCode::Char('['), KeyModifiers::NONE),
            );
            assert_eq!(ui.view, View::Desk);
            assert!(ui.embed.is_none());
            assert_eq!(ui.selected_terminal().as_deref(), Some("a"));
        }
    }

    #[test]
    fn failed_attach_releases_action_lock() {
        for plan in [
            json!({"argv":42}),
            json!({"adapter":"herdr-session","argv":["/nonexistent/daedalus-test-stream"]}),
        ] {
            let mut ui = workspace();
            ui.busy = true;
            ui.action_pending = true;
            open_embed(&mut ui, &plan);
            assert!(!ui.busy && !ui.action_pending);
            assert!(ui.status_error && ui.embed.is_none());
        }
    }

    #[test]
    fn configured_frame_and_preview_intervals_are_used() {
        let mut ui = workspace();
        ui.theme.reduced_motion = true;
        ui.settings.reduced_motion_frame_ms = 777;
        assert_eq!(frame_interval(&ui), Duration::from_millis(777));
        ui.saver.since = Some(Instant::now());
        ui.settings.still_saver_frame_ms = 888;
        assert_eq!(frame_interval(&ui), Duration::from_millis(888));
        ui.saver.since = None;
        ui.theme.reduced_motion = false;
        ui.busy = true;
        ui.settings.animation_frame_ms = 44;
        assert_eq!(frame_interval(&ui), Duration::from_millis(44));
        ui.busy = false;
        ui.view = View::Tiles;
        ui.preview_targets = vec!["a".into()];
        ui.preview_sent = ui.preview_targets.clone();
        ui.last_preview = Some(Instant::now() - Duration::from_millis(1000));
        ui.settings.preview_interval_ms = 5000;
        assert!(!previews_due(&ui));
        ui.settings.preview_interval_ms = 100;
        assert!(previews_due(&ui));
    }
    #[test]
    fn large_preview_batches_cover_every_pane_and_restart_on_tab_change() {
        let mut ui = workspace();
        ui.preview_targets = (0..51).map(|id| id.to_string()).collect();
        ui.preview_rows = 10;
        ui.preview_offsets.insert("50".into(), 12);
        let first = next_preview_batch(&mut ui);
        assert_eq!(first["nodes"].as_array().unwrap().len(), 48);
        assert_eq!(first["rows"], 10);
        let last = next_preview_batch(&mut ui);
        assert_eq!(last["nodes"], json!(["48", "49", "50"]));
        assert_eq!(last["rows"], 22);
        assert_eq!(ui.preview_sent, ui.preview_targets);
        assert_eq!(next_preview_batch(&mut ui), first);
        ui.preview_targets = vec!["new".into()];
        assert_eq!(next_preview_batch(&mut ui)["nodes"], json!(["new"]));
        ui.view = View::Desk;
        ui.preview_targets.push("neighbor".into());
        assert_eq!(
            next_preview_batch(&mut ui)["nodes"],
            json!(["new", "neighbor"])
        );
    }

    #[test]
    fn previews_are_requested_only_for_on_screen_terminals_when_idle() {
        let mut ui = workspace();
        ui.view = View::Tiles;
        ui.preview_targets = vec!["a".into()];
        assert!(previews_due(&ui));
        ui.dialog = Some(Dialog::default());
        assert!(!previews_due(&ui));
        ui.dialog = None;
        ui.action_pending = true;
        assert!(!previews_due(&ui));
        ui.action_pending = false;
        // The Tree's Details panel previews its selection the same way.
        ui.view = View::Tree;
        assert!(previews_due(&ui));
        // Focus reads only the other terminals of a split tab it draws.
        ui.view = View::Focus;
        assert!(previews_due(&ui));
        ui.preview_targets.clear();
        assert!(!previews_due(&ui));
        ui.preview_targets = vec!["a".into()];
        ui.view = View::Tree;
        // The same terminal refreshes every two seconds, not more often.
        ui.last_preview = Some(Instant::now());
        ui.preview_sent = ui.preview_targets.clone();
        assert!(!previews_due(&ui));
        // A newly selected one is read as soon as the last read has settled.
        ui.preview_targets = vec!["b".into()];
        assert!(!previews_due(&ui));
        ui.last_preview = Some(
            Instant::now()
                - Duration::from_millis(ui.settings.preview_settle_ms)
                - Duration::from_millis(1),
        );
        assert!(previews_due(&ui));
        ui.preview_targets.clear();
        ui.last_preview = None;
        assert!(!previews_due(&ui));
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "child process fixture; invoked explicitly by the detach tests"]
    fn idle_stream_fixture() {
        loop {
            let mut line = String::new();
            if std::io::stdin().read_line(&mut line).unwrap() == 0
                || line.contains("terminal.release")
            {
                break;
            }
        }
    }
    fn idle_stream_argv() -> Vec<String> {
        #[cfg(unix)]
        return vec![
            "/bin/sh".into(),
            "-c".into(),
            "while read line; do :; done".into(),
        ];
        #[cfg(windows)]
        return vec![
            std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            "--exact".into(),
            "cli_tests::idle_stream_fixture".into(),
            "--ignored".into(),
        ];
    }
    #[cfg(windows)]
    #[test]
    fn quit_fixture_worker() {
        let Ok(mode) = std::env::var("DAEDALUS_TEST_WORKER") else {
            return;
        };
        if mode == "hang" {
            std::thread::sleep(Duration::from_secs(30));
            return;
        }
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        std::fs::write(std::env::var_os("DAEDALUS_TEST_SAVED").unwrap(), line).unwrap();
    }
    #[test]
    fn quitting_lets_the_backend_save_before_it_stops() {
        let folder = std::env::temp_dir().join(format!("daedalus-quit-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let saved = folder.join("saved");
        // A stand-in backend: reads the quit request, takes a moment, saves.
        #[cfg(unix)]
        let mut child = Command::new("sh")
            .arg("-c")
            .arg("read line; sleep 0.2; printf '%s' \"$line\" > \"$1\"")
            .arg("sh")
            .arg(&saved)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        #[cfg(windows)]
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "cli_tests::quit_fixture_worker", "--nocapture"])
            .env("DAEDALUS_TEST_WORKER", "save")
            .env("DAEDALUS_TEST_SAVED", &saved)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let mut host = Host { child, input };
        host.send(json!({"op":"quit","view":{"mode":"tiles"}}))
            .unwrap();
        assert!(host.wait_exit(Duration::from_millis(1500), Duration::from_millis(15)));
        drop(host);
        let line = std::fs::read_to_string(&saved).unwrap();
        assert!(line.contains("\"mode\":\"tiles\""), "{line}");
        std::fs::remove_dir_all(&folder).unwrap();
        // A backend that never exits is stopped after the wait.
        #[cfg(unix)]
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        #[cfg(windows)]
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "cli_tests::quit_fixture_worker", "--nocapture"])
            .env("DAEDALUS_TEST_WORKER", "hang")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let mut host = Host { child, input };
        assert!(!host.wait_exit(Duration::from_millis(50), Duration::from_millis(15)));
    }
    #[test]
    fn switching_views_is_remembered_once_it_settles() {
        let mut ui = workspace();
        ui.view = View::Tree;
        press(&mut ui, KeyCode::Char(']'));
        assert_eq!(ui.view, View::Desk);
        assert_eq!(view_state(&ui)["mode"], "tree");
        press(&mut ui, KeyCode::Char(']'));
        assert_eq!(ui.view, View::Cube);
        assert_eq!(view_state(&ui)["mode"], "cube");
        press(&mut ui, KeyCode::Char(']'));
        assert_eq!(ui.view, View::Tree);
        assert!(ui.sizes_changed.is_some());
    }
    fn option_key(ui: &mut Ui, code: KeyCode) {
        options_key(ui, KeyEvent::new(code, KeyModifiers::NONE));
    }
    #[test]
    fn bindings_overlay_blocks_paste_and_rest_and_new_workspace_works_without_selection() {
        let mut ui = workspace();
        key_event(&mut ui, KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE));
        assert!(ui.binding_search.is_some());
        assert!(!may_rest(&ui));
        assert!(matches!(paste(&mut ui, "do not send"), Step::Continue));
        key_event(&mut ui, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        let Step::Send(request) = key_event(
            &mut ui,
            KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
        ) else {
            panic!("new workspace must be accessible")
        };
        assert_eq!(request["action"], "project.new");
    }
    #[test]
    fn configuration_option_opens_settings_without_changing_preferences() {
        let mut ui = workspace();
        let before = view_state(&ui);
        open_options(&mut ui);
        option_key(&mut ui, KeyCode::Enter);
        assert!(ui.options.is_none());
        assert_eq!(ui.page, 4);
        assert_eq!(before, view_state(&ui));
    }
    #[test]
    fn options_open_with_comma_change_in_place_and_are_remembered() {
        let mut ui = workspace();
        ui.view = View::Tree;
        press(&mut ui, KeyCode::Char(','));
        assert!(ui.options.is_some());
        // Move past Configuration and Terminal order to the Details panel.
        option_key(&mut ui, KeyCode::Down);
        option_key(&mut ui, KeyCode::Down);
        option_key(&mut ui, KeyCode::Right);
        assert!(!ui.prefs.details);
        assert!(ui.sizes_changed.is_some(), "remembered once it settles");
        assert_eq!(view_state(&ui)["details"], "off");
        option_key(&mut ui, KeyCode::Enter);
        assert!(ui.prefs.details);
        // An item's own key works inside Options too, and moves the choice to it.
        option_key(&mut ui, KeyCode::Char('o'));
        assert_eq!(ui.order, Order::Layout);
        assert_eq!(
            Item::ALL[ui.options.as_ref().unwrap().selected],
            Item::Order
        );
        // Home reaches Configuration; Up wraps to the update command.
        option_key(&mut ui, KeyCode::Home);
        option_key(&mut ui, KeyCode::Up);
        option_key(&mut ui, KeyCode::Enter);
        assert!(ui.options.is_none() && ui.updates_requested);
        open_options(&mut ui);
        ui.sizes.details = 70;
        option_key(&mut ui, KeyCode::Char('='));
        assert_eq!(ui.sizes, Sizes::default());
        // Motion off holds everything still; the environment's choice wins.
        let motion = Item::ALL.iter().position(|i| *i == Item::Motion).unwrap();
        ui.options.as_mut().unwrap().selected = motion;
        option_key(&mut ui, KeyCode::Right);
        assert!(!ui.prefs.motion && ui.theme.reduced_motion);
        option_key(&mut ui, KeyCode::Right);
        assert!(ui.prefs.motion && !ui.theme.reduced_motion);
        ui.still = true;
        ui.theme.reduced_motion = true;
        option_key(&mut ui, KeyCode::Right);
        assert!(ui.theme.reduced_motion, "reduced motion stays set");
        option_key(&mut ui, KeyCode::Esc);
        assert!(ui.options.is_none());
        // The key bar choice is remembered too.
        press(&mut ui, KeyCode::Char('?'));
        assert_eq!(view_state(&ui)["keys"], "off");
    }
    #[test]
    fn options_follow_clicks_and_close_on_a_click_outside() {
        let mut ui = workspace();
        open_options(&mut ui);
        let row = |i: usize| ratatui::layout::Rect::new(10, 5 + i as u16, 40, 1);
        ui.option_hits = (0..Item::ALL.len()).map(|i| (row(i), i)).collect();
        ui.option_panel = ratatui::layout::Rect::new(8, 3, 50, 20);
        let click = |column, row| MouseEvent {
            kind: MouseEventKind::Down(event::MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        let pinned = Item::ALL.iter().position(|i| *i == Item::Pinned).unwrap();
        mouse_event(&mut ui, click(12, 5 + pinned as u16));
        assert!(!ui.prefs.pinned);
        assert_eq!(ui.options.as_ref().unwrap().selected, pinned);
        mouse_event(&mut ui, click(9, 4));
        assert!(ui.options.is_some(), "inside the panel, between rows");
        mouse_event(&mut ui, click(100, 30));
        assert!(ui.options.is_none());
    }
    #[test]
    fn a_terminal_in_the_sidebar_is_selected_then_opened() {
        let mut ui = workspace();
        ui.page = 2;
        ui.view = View::Tiles;
        ui.pinned_only = true;
        ui.side_hits = vec![(ratatui::layout::Rect::new(1, 20, 20, 1), "a".into())];
        let click = MouseEvent {
            kind: MouseEventKind::Down(event::MouseButton::Left),
            column: 3,
            row: 20,
            modifiers: KeyModifiers::NONE,
        };
        // a is not pinned: the filter gives way so it can be selected.
        assert!(matches!(mouse_event(&mut ui, click), Step::Continue));
        assert_eq!(ui.page, WORKSPACES);
        assert!(!ui.pinned_only);
        assert_eq!(ui.selected_terminal().as_deref(), Some("a"));
        let step = mouse_event(&mut ui, click);
        assert_eq!(ui.view, View::Focus);
        assert!(matches!(step, Step::Send(v) if v["action"] == "terminal.watch"));
    }
    #[test]
    fn question_mark_toggles_the_shortcut_bar_but_not_while_searching() {
        let mut ui = workspace();
        press(&mut ui, KeyCode::Char('?'));
        assert!(ui.hide_keys);
        press(&mut ui, KeyCode::Char('?'));
        assert!(!ui.hide_keys);
        ui.searching = true;
        press(&mut ui, KeyCode::Char('?'));
        assert!(!ui.hide_keys);
        assert!(ui.filter.ends_with('?'));
    }
    #[test]
    fn number_keys_follow_the_sidebar_and_zero_is_the_tenth_page() {
        let mut ui = workspace();
        assert_eq!(ui.page_count(), COMMANDS + 1);
        for (key, page) in [('9', 8), ('0', 9), ('1', 0), ('6', 5)] {
            press(&mut ui, KeyCode::Char(key));
            assert_eq!(ui.page, page, "key {key}");
        }
        // Commands keeps Ctrl+P; no number key reaches it.
        assert!((0..10).all(|d| digit_page(char::from(b'0' + d)) < COMMANDS));
    }
    #[test]
    fn configuration_value_is_not_interpreted_as_a_subcommand() {
        let (setup, _, args) =
            parse_args(vec!["tui".into(), "--config-dir".into(), "setup".into()]).unwrap();
        assert!(!setup);
        assert_eq!(args, vec!["--config-dir", "setup"]);
        assert!(parse_args(vec!["--config-dir".into()]).is_err());
        assert!(parse_args(vec!["--unknown".into()]).is_err());
        // One release number: the repository's VERSION file and this crate.
        assert_eq!(
            include_str!("../../../VERSION").trim(),
            env!("CARGO_PKG_VERSION")
        );
    }

    #[test]
    fn native_state_deserializes_into_unchanged_tui_model() {
        use daedalus_tui::app::{
            backend, config::ControlConfig, presentation::Context, tree::ProjectionContext,
        };
        let fixture: Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/tree-projection.json"))
                .unwrap();
        let config = ControlConfig::fresh(std::path::Path::new(crate::test_support::path(
            "/tmp/project",
        )))
        .unwrap();
        let local = json!({});
        let context = Context {
            config: &config,
            config_dir: std::path::Path::new(crate::test_support::path("/tmp/example")),
            home: None,
            snapshot: &fixture["snapshot"],
            health: &fixture["health"],
            local: &local,
            layouts: None,
            show_saved: true,
            demo: false,
            refresh_error: false,
            pending: false,
            last_success: Some(1120.0),
            now: 1120.0,
            telegram_token_saved: Some(false),
        };
        let projection = ProjectionContext {
            hostname: "fixture-host".into(),
            home: crate::test_support::path("/home/example").into(),
            now: 1120.0,
            pins: fixture["context"]["pins"].as_array().unwrap().clone(),
            ..ProjectionContext::default()
        };
        let frame = backend::assemble(&context, &projection, 0, "", true, true).unwrap();
        let expected_nodes = frame["tree"].as_array().unwrap().len();
        let snapshot: Snapshot = serde_json::from_value(frame).unwrap();
        assert_eq!(snapshot.sections.len(), 11);
        assert_eq!(snapshot.terminal_actions.len(), 23);
        assert_eq!(snapshot.tree.len(), expected_nodes);
        assert!(expected_nodes > 0);
        assert!(!snapshot.catalog.is_empty());
        assert!(!snapshot.overview.connections.is_empty());
    }
    fn focus_with_divider() -> Ui {
        let mut ui = workspace();
        model::tests::split(&mut ui);
        ui.view = View::Focus;
        ui.focus_target = "a".into();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 40)).unwrap();
        terminal.draw(|frame| view::draw(frame, &mut ui)).unwrap();
        assert_eq!(ui.pane_dividers.len(), 1);
        ui
    }
    fn divider_event(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }
    #[test]
    fn divider_requests_use_the_latest_saved_movement_policy() {
        let mut ui = focus_with_divider();
        let edge = ui.pane_dividers[0].clone();
        let layout = ui.tab_layout(&edge.leading).unwrap().clone();
        ui.snapshot.resize_settings.max_cells = 1;
        let Step::Send(request) = pane_resize_request(&mut ui, edge, layout, 5) else {
            panic!("valid divider should submit")
        };
        assert_eq!(request["resize"]["cells"], 1);
        assert!(!ui.action_pending);
    }
    #[test]
    fn focus_divider_drag_previews_then_submits_one_exact_native_resize() {
        let mut ui = focus_with_divider();
        let original = ui.tab_layout("a").unwrap().clone();
        let edge = ui.pane_dividers[0].clone();
        let (x, y) = (edge.area.x, edge.area.y + 1);
        assert!(matches!(
            mouse_event(
                &mut ui,
                divider_event(MouseEventKind::Down(event::MouseButton::Left), x, y)
            ),
            Step::Continue
        ));
        assert!(matches!(
            mouse_event(
                &mut ui,
                divider_event(MouseEventKind::Drag(event::MouseButton::Left), x + 10, y)
            ),
            Step::Continue
        ));
        assert_eq!(
            ui.tab_layout("a"),
            Some(&original),
            "drag does not fake a changed backend layout"
        );
        assert!(ui.pane_resize.as_ref().unwrap().cells > 0);
        let step = mouse_event(
            &mut ui,
            divider_event(MouseEventKind::Up(event::MouseButton::Left), x + 10, y),
        );
        let Step::Send(request) = step else {
            panic!("release must submit once")
        };
        assert_eq!(request["action"], "terminal.resize");
        assert_eq!(request["node"], "a");
        assert_eq!(request["resize"]["peer"], "b");
        assert_eq!(request["resize"]["axis"], "horizontal");
        assert_eq!(
            request["resize"]["layout"],
            serde_json::to_value(original).unwrap()
        );
        assert_eq!(request["resize"]["cells"], edge.cells((x, y), (x + 10, y)));
        assert!(ui.pane_resize.is_none());
        assert!(matches!(
            mouse_event(
                &mut ui,
                divider_event(MouseEventKind::Up(event::MouseButton::Left), x + 10, y)
            ),
            Step::Continue
        ));
    }
    #[test]
    fn focus_resize_cancellation_and_changed_layout_never_send_mutations() {
        let mut ui = focus_with_divider();
        let edge = ui.pane_dividers[0].clone();
        let (x, y) = (edge.area.x, edge.area.y + 1);
        mouse_event(
            &mut ui,
            divider_event(MouseEventKind::Down(event::MouseButton::Left), x, y),
        );
        key_event(&mut ui, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(ui.pane_resize.is_none());
        assert!(matches!(
            mouse_event(
                &mut ui,
                divider_event(MouseEventKind::Up(event::MouseButton::Left), x + 10, y)
            ),
            Step::Continue
        ));
        mouse_event(
            &mut ui,
            divider_event(MouseEventKind::Down(event::MouseButton::Left), x, y),
        );
        ui.snapshot.tree[0].layout.as_mut().unwrap().panes[0].w -= 1;
        assert!(matches!(
            mouse_event(
                &mut ui,
                divider_event(MouseEventKind::Up(event::MouseButton::Left), x + 10, y)
            ),
            Step::Continue
        ));
        assert!(ui.status.contains("layout changed"));
    }
    #[test]
    fn focus_alt_arrows_resize_real_divider_instead_of_details_panel() {
        let mut ui = focus_with_divider();
        let sizes = ui.sizes;
        let Step::Send(request) =
            key_event(&mut ui, KeyEvent::new(KeyCode::Right, KeyModifiers::ALT))
        else {
            panic!("Alt+Right must resize the split")
        };
        assert_eq!(request["resize"]["cells"], 2);
        assert_eq!(ui.sizes, sizes);
        ui.focus_target = "b".into();
        let Step::Send(request) =
            key_event(&mut ui, KeyEvent::new(KeyCode::Left, KeyModifiers::ALT))
        else {
            panic!("Alt+Left must use the left divider")
        };
        assert_eq!(request["node"], "a");
        assert_eq!(request["resize"]["cells"], -2);
        ui.zoomed = true;
        assert!(matches!(
            key_event(&mut ui, KeyEvent::new(KeyCode::Left, KeyModifiers::ALT)),
            Step::Continue
        ));
    }
    #[test]
    fn wall_presets_clear_stale_filters_and_focus_tree_clicks_open_exact_panes() {
        let mut ui = workspace();
        ui.filter = "old filter".into();
        ui.pinned_only = true;
        press(&mut ui, KeyCode::Char('B'));
        assert_eq!(ui.view, View::Wall);
        assert!(ui.working_only && !ui.pinned_only && ui.filter.is_empty());
        press(&mut ui, KeyCode::Char('W'));
        assert!(!ui.working_only && !ui.pinned_only);
        ui.view = View::Focus;
        ui.focus_target = "a".into();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 40)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let (rect, _, branch) = ui
            .focus_tree_hits
            .iter()
            .find(|(_, id, _)| id == "b")
            .cloned()
            .unwrap();
        assert!(!branch, "a pane with an agent child must remain clickable");
        let step = mouse_event(
            &mut ui,
            MouseEvent {
                kind: MouseEventKind::Down(event::MouseButton::Left),
                column: rect.x,
                row: rect.y,
                modifiers: KeyModifiers::NONE,
            },
        );
        let Step::Send(request) = step else {
            panic!("expected watch request")
        };
        assert_eq!(request["node"], "b");
        assert_eq!(request["action"], "terminal.watch");
        assert_eq!(ui.focus_target, "b");
        assert!(ui.focus_tree_reveal);
    }
    #[test]
    fn crowded_wall_click_selects_then_double_click_attaches_in_place() {
        let mut ui = workspace();
        ui.view = View::Wall;
        let template = ui.snapshot.tree[1].clone();
        for i in 0..26 {
            let mut node = template.clone();
            node.id = format!("fleet-{i}");
            ui.snapshot.tree.push(node);
        }
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 44)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        assert!(ui.wall_roster);
        let (rect, index) = *ui
            .tile_hits
            .iter()
            .find(|(_, index)| *index > 0 && !ui.tiles()[*index].id.is_empty())
            .unwrap();
        let event = MouseEvent {
            kind: MouseEventKind::Down(event::MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        };
        assert!(matches!(mouse_event(&mut ui, event), Step::Continue));
        assert_eq!(ui.view, View::Wall);
        assert_eq!(ui.tile, index);
        let Step::Send(request) = mouse_event(&mut ui, event) else {
            panic!("attach request")
        };
        assert_eq!(request["action"], "terminal.attach");
        assert_eq!(request["node"], ui.tiles()[index].id);
        assert_eq!(ui.view, View::Wall);
    }
    #[test]
    fn click_outside_a_terminal_detaches_on_wall_and_tiles() {
        for view in [View::Wall, View::Tiles] {
            let mut ui = workspace();
            ui.set_view(view);
            ui.reveal("a");
            let plan = json!({
                "adapter":"herdr-session", "mode":"control", "node":"a",
                "argv": idle_stream_argv()
            });
            open_embed(&mut ui, &plan);
            assert!(ui.embed.is_some());
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 44)).unwrap();
            terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
            let blank = (0..44)
                .flat_map(|row| (0..160).map(move |column| (column, row)))
                .find(|&(column, row)| {
                    let point = ratatui::layout::Position::new(column, row);
                    !ui.tile_hits.iter().any(|(rect, _)| rect.contains(point))
                        && !ui.pane_hits.iter().any(|(rect, _)| rect.contains(point))
                        && !ui.nav_hits.iter().any(|(rect, _)| rect.contains(point))
                        && !ui.side_hits.iter().any(|(rect, _)| rect.contains(point))
                        && !ui.view_hits.iter().any(|(rect, _)| rect.contains(point))
                        && !ui.quick_hits.iter().any(|(rect, _)| rect.contains(point))
                        && !ui.list_hits.iter().any(|(rect, _)| rect.contains(point))
                        && !ui.handles.iter().any(|handle| handle.area.contains(point))
                })
                .unwrap_or_else(|| panic!("no empty cell in {view:?}"));
            let click = MouseEvent {
                kind: MouseEventKind::Down(event::MouseButton::Left),
                column: blank.0,
                row: blank.1,
                modifiers: KeyModifiers::NONE,
            };
            assert!(matches!(mouse_event(&mut ui, click), Step::Continue));
            assert!(ui.embed.is_none(), "{view:?} stays attached");
            assert_eq!(ui.view, view);
            assert!(ui.status.contains("Detached"));
        }
    }
    #[cfg(unix)]
    #[test]
    fn map_maximize_and_back_keep_the_same_input_stream_and_split_geometry() {
        let mut ui = workspace();
        ui.view = View::Map;
        ui.reveal("a");
        let mut other = ui.terminal_node("a").unwrap().clone();
        other.id = "other-pane".into();
        other.parent = "other-tab".into();
        ui.snapshot.tree.push(other);
        ui.snapshot.tree.push(crate::model::Node {
            id: "other-tab".into(),
            kind: "tab".into(),
            ..crate::model::Node::default()
        });
        map::arrangement(&mut ui, "columns");
        ui.map.ratio = 65;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(180, 44)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let cards = ui.map.cards.clone();
        let primary = ui.map.primary.clone();
        let peer = ui.map.peer.clone();
        let plan = embed::Plan {
            adapter: "native-session".into(),
            mode: "control".into(),
            node: "a".into(),
            argv: vec!["/bin/sh".into(), "-c".into(), "exec /bin/cat".into()],
            ..Default::default()
        };
        let mut stream = embed::Embed::start(plan, 20, 80).unwrap();
        stream.phase = embed::Phase::Live;
        stream.parser.process(b"SAME_STREAM");
        ui.embed = Some(stream);
        let button = ui
            .map
            .fullscreen_hits
            .iter()
            .find(|(_, id)| id == "a")
            .unwrap()
            .0;
        let click = |r: ratatui::layout::Rect| MouseEvent {
            kind: MouseEventKind::Down(event::MouseButton::Left),
            column: r.x,
            row: r.y,
            modifiers: KeyModifiers::NONE,
        };
        assert!(matches!(
            mouse_event(&mut ui, click(button)),
            Step::Continue
        ));
        assert_eq!(ui.view, View::Focus);
        assert_eq!(ui.fullscreen_from, Some(View::Map));
        assert_eq!(ui.embed.as_ref().unwrap().mode, Mode::Control);
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let back = ui.fullscreen_back.unwrap();
        assert!(matches!(mouse_event(&mut ui, click(back)), Step::Continue));
        assert_eq!(ui.view, View::Map);
        assert_eq!(ui.selected_terminal().as_deref(), Some("a"));
        assert_eq!(ui.embed.as_ref().unwrap().mode, Mode::Control);
        assert!(
            ui.embed
                .as_ref()
                .unwrap()
                .parser
                .screen()
                .contents()
                .contains("SAME_STREAM")
        );
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        assert_eq!(ui.map.cards, cards);
        assert_eq!(ui.map.split, "columns");
        assert_eq!(ui.map.ratio, 65);
        assert_eq!(ui.map.primary, primary);
        assert_eq!(ui.map.peer, peer);
    }
    #[test]
    fn f11_fills_the_screen_and_returns_to_the_wall() {
        let mut ui = workspace();
        ui.view = View::Wall;
        ui.reveal("a");
        let Step::Send(request) =
            key_event(&mut ui, KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE))
        else {
            panic!("fullscreen watches the selected terminal");
        };
        assert_eq!(request["action"], "terminal.watch");
        assert_eq!(ui.view, View::Focus);
        assert!(ui.zoomed);
        assert_eq!(ui.fullscreen_from, Some(View::Wall));
        assert!(matches!(
            key_event(&mut ui, KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE),),
            Step::Continue
        ));
        assert_eq!(ui.view, View::Wall);
        assert!(!ui.zoomed);
        assert!(ui.fullscreen_from.is_none());
        assert!(ui.status.contains("Left fullscreen"));

        ui.view = View::Focus;
        ui.previous = View::Tiles;
        ui.focus_target = "a".into();
        ui.zoomed = false;
        key_event(&mut ui, KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE));
        assert_eq!(ui.view, View::Focus);
        assert!(ui.zoomed);
        key_event(&mut ui, KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE));
        assert_eq!(ui.view, View::Focus);
        assert!(!ui.zoomed);
    }
    #[test]
    fn focus_tree_disclosure_toggles_pane_children_and_session_click_targets_parent() {
        let mut ui = workspace();
        ui.view = View::Focus;
        ui.focus_target = "a".into();
        ui.snapshot
            .tree
            .iter_mut()
            .find(|n| n.id == "b")
            .unwrap()
            .children = true;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 50)).unwrap();
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let (rect, _) = ui
            .focus_tree_toggles
            .iter()
            .find(|(_, id)| id == "b")
            .cloned()
            .unwrap();
        let event = MouseEvent {
            kind: MouseEventKind::Down(event::MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        };
        assert!(matches!(mouse_event(&mut ui, event), Step::Continue));
        assert!(ui.collapsed.contains("b"));
        assert_eq!(ui.focus_target, "a");
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        assert!(!ui.focus_tree_hits.iter().any(|(_, id, _)| id == "b-agent"));
        assert!(matches!(mouse_event(&mut ui, event), Step::Continue));
        terminal.draw(|f| view::draw(f, &mut ui)).unwrap();
        let rect = ui
            .focus_tree_hits
            .iter()
            .find(|(_, id, _)| id == "b-agent")
            .unwrap()
            .0;
        let Step::Send(request) = mouse_event(
            &mut ui,
            MouseEvent {
                column: rect.x,
                row: rect.y,
                ..event
            },
        ) else {
            panic!("session must open parent pane read-only")
        };
        assert_eq!(request["node"], "b");
        assert_eq!(request["action"], "terminal.watch");
        assert_eq!(ui.focus_target, "b");
    }
    #[test]
    fn one_click_enters_map_input_and_wheel_never_changes_selection() {
        let mut ui = workspace();
        ui.view = View::Map;
        let tiles = ui.tiles();
        assert!(tiles.len() > 1);
        let clicked = tiles.iter().position(|t| t.id == "a").unwrap();
        ui.tile_hits = vec![(ratatui::layout::Rect::new(0, 3, 50, 20), clicked)];
        let event = |kind| MouseEvent {
            kind,
            column: 10,
            row: 10,
            modifiers: KeyModifiers::NONE,
        };
        let Step::Send(request) = mouse_event(
            &mut ui,
            event(MouseEventKind::Down(event::MouseButton::Left)),
        ) else {
            panic!("single click should attach")
        };
        assert_eq!(request["action"], "terminal.attach");
        assert_eq!(request["node"], tiles[clicked].id);
        let selected = ui.selected_terminal();
        assert!(terminal_scroll(&mut ui, event(MouseEventKind::ScrollUp)));
        assert_eq!(ui.selected_terminal(), selected);
        assert!(
            ui.preview_offsets
                .get(&tiles[clicked].id)
                .is_some_and(|n| *n > 0)
        );
        assert!(terminal_scroll(&mut ui, event(MouseEventKind::ScrollDown)));
        assert_eq!(ui.preview_offsets[&tiles[clicked].id], 0);
    }
    #[test]
    fn theme_choice_is_immediate_and_round_trips_with_view_preferences() {
        let mut ui = workspace();
        let original = ui.theme.palette;
        change_option(&mut ui, Item::Palette, true);
        assert_ne!(ui.theme.palette, original);
        let value = view_state(&ui);
        let apply: model::Apply = serde_json::from_value(value).unwrap();
        let mut restored = workspace();
        restored.snapshot.workspace.apply = apply;
        let state = std::mem::take(&mut restored.snapshot);
        restored.update(state);
        assert_eq!(restored.theme.palette, ui.theme.palette);
    }
}
