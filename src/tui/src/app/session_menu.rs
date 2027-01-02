//! Stateful version-two dialogs for the existing session controls. Replies are
//! validated before consuming a pending step; confirmed effects are single-use.
use super::{
    backend::Source,
    config::ControlConfig,
    registry,
    session_actions::{AttachMode, CheckpointRow, SaveRequest},
    tree,
    workspace_actions::WorkspaceRequest,
};
use crate::{
    adapters::terminal_actions::{Action, Placement, Receipt},
    core::{
        checkpoints::{Capabilities, Checkpoint, Operation},
        layouts::{Layouts, TerminalRef},
    },
};
use serde_json::{Value, json};
type Result<T> = std::result::Result<T, String>;

pub enum Request {
    HookSwitch {
        expected: Box<super::hook_runtime::Registration>,
        option: String,
    },
    ReleaseGoal {
        id: String,
        scope: crate::core::goal_store::Scope,
        epoch: i64,
    },
    GatewayLoad,
    Report(String),
    Harness(Box<super::harness_menu::Run>),
    Workspace(Box<WorkspaceRequest>),
    ProfiledWorkspace(Box<WorkspaceRequest>, Box<super::launch_profiles::Choice>),
    Native(Value),
    Configure {
        expected: Box<ControlConfig>,
        updated: Box<ControlConfig>,
    },
    Save {
        pane: Value,
        request: SaveRequest,
    },
    Load(String),
    Remove(String),
    Live(Value),
    HandoffTargets,
    Capabilities(String),
    Licenses(String),
    Launch {
        profile: Box<super::launch_profiles::Choice>,
        checkpoint: Box<Checkpoint>,
        key: Option<String>,
        operation: Operation,
        target: Capabilities,
        parent: Value,
        source: Option<Value>,
        placement: Placement,
        license: Option<super::fork_licenses::Choice>,
    },
    Attach {
        pane: Value,
        mode: AttachMode,
        node: String,
    },
    Duplicate {
        source: Value,
        destination: Value,
        read_only: bool,
    },
    Link {
        source: Value,
        destination: Value,
    },
    Unlink(Value),
    Terminal {
        pane: Value,
        action: Action,
    },
}
pub enum Answer {
    Gateway(Option<super::gateway::Config>),
    Configured {
        configuration: Box<ControlConfig>,
        message: String,
    },
    Saved(CheckpointRow),
    Live {
        checkpoint: Checkpoint,
        source: Value,
    },
    HandoffTargets(Vec<&'static str>),
    Capabilities(Capabilities),
    Licenses(Vec<super::fork_licenses::Choice>),
    Receipt(Receipt),
    Frame(Value),
    Text(String),
}
#[derive(Clone)]
pub struct View {
    pub snapshot: Value,
    pub health: Value,
    pub layouts: Layouts,
    pub selected: Option<Value>,
    pub checkpoint: Option<String>,
    pub node: String,
}
#[derive(Default, Debug)]
pub struct Outcome {
    pub open_terminal: Option<Value>,
    pub setup_directory: Option<std::path::PathBuf>,
    pub configuration: Option<ControlConfig>,
    pub frames: Vec<Value>,
    pub refresh: bool,
    pub restore: bool,
    pub layouts: Option<Layouts>,
    pub message: String,
}
struct Pending {
    id: u64,
    mode: &'static str,
    choices: Vec<String>,
    stage: Stage,
}
#[derive(Default)]
pub struct SessionMenu {
    orchestration: super::orchestration_menu::Menu,
    project: super::project_menu::Menu,
    wizard: super::wizard_menu::Menu,
    workflows: super::workflow_menu::Menu,
    harness: super::harness_menu::Menu,
    hooks: super::hook_menu::Menu,
    telegram: super::telegram_menu::Menu,
    memory: super::memory_menu::Menu,
    dashboard: super::dashboard_menu::Menu,
    history: super::history_menu::Menu,
    control: super::control_menu::Menu,
    pending: Option<Pending>,
    view: Option<View>,
    spawn_anchor: Option<Value>,
    quick_fork: bool,
    catalog: super::launch_profiles::Catalog,
    profile: super::launch_profiles::Choice,
}
struct Launch {
    checkpoint: Checkpoint,
    key: Option<String>,
    operation: Operation,
    target: Capabilities,
    parent: Value,
    source: Option<Value>,
    placement: Placement,
    license: Option<super::fork_licenses::Choice>,
}
enum Commit {
    Workspace(Box<WorkspaceRequest>),
    Native(Value),
    Configure {
        expected: Box<ControlConfig>,
        updated: Box<ControlConfig>,
    },
    Save {
        pane: Value,
        request: SaveRequest,
        open_after: bool,
    },
    Remove(String),
    Launch(Box<Launch>),
    Terminal {
        pane: Value,
        action: Action,
    },
    Duplicate {
        source: Value,
        destination: Value,
        read_only: bool,
    },
    Link {
        source: Value,
        destination: Value,
    },
    Unlink(Value),
    DeleteLayout(String),
}
enum Stage {
    RuntimeRoot(Box<ControlConfig>),
    RuntimeValue {
        key: String,
        expected: Box<ControlConfig>,
    },
    InterfaceRoot(Box<ControlConfig>),
    InterfaceValue {
        key: String,
        expected: Box<ControlConfig>,
    },
    HookTool(String),
    HookSwitch(Box<super::hook_runtime::Registration>, String),
    GoalSelect(Vec<Value>),
    GoalRelease(Value),
    ProjectBackend,
    ProjectServer {
        backend: crate::core::identity::Backend,
        panes: Vec<Value>,
    },
    ProjectName {
        backend: crate::core::identity::Backend,
        anchor: Option<Value>,
    },
    ProjectPath {
        backend: crate::core::identity::Backend,
        anchor: Option<Value>,
        name: String,
    },
    Organize(Value),
    OrganizeLabel {
        pane: Value,
        operation: String,
    },
    WorkspaceTool(Box<WorkspaceRequest>),
    WorkspacePermission(Box<WorkspaceRequest>, String),
    Native(Value),
    Output(bool),
    Pick {
        action: String,
        panes: Vec<Value>,
    },
    Terminal(Value),
    LinkedViews(Vec<Value>),
    ChooseCheckpoint(Vec<String>),
    SaveName {
        pane: Value,
        open_after: bool,
    },
    SaveKind {
        pane: Value,
        name: String,
        open_after: bool,
    },
    Identity(Box<Commit>, String),
    Confirm(Box<Commit>),
    Checkpoint(CheckpointRow),
    Fork {
        pane: Value,
        checkpoint: Checkpoint,
    },
    License {
        checkpoint: Checkpoint,
        key: Option<String>,
        source: Option<Value>,
        choices: Vec<super::fork_licenses::Choice>,
    },
    Target {
        checkpoint: Checkpoint,
        key: Option<String>,
        source: Option<Value>,
    },
    Destination {
        checkpoint: Checkpoint,
        key: Option<String>,
        operation: Operation,
        target: Capabilities,
        source: Option<Value>,
        panes: Vec<Value>,
        license: Option<super::fork_licenses::Choice>,
    },
    Text {
        pane: Value,
        rename: bool,
    },
    Duplicate(Value),
    NewDestination(Vec<Value>),
    ViewerDestination {
        source: Value,
        panes: Vec<Value>,
    },
    ViewerAccess {
        source: Value,
        destination: Value,
    },
    LinkDestination {
        source: Value,
        panes: Vec<Value>,
    },
    LayoutName,
    PickLayout(Vec<String>),
    Layout(String),
}
pub fn available(id: &str) -> bool {
    if matches!(id, "workspace.orchestrate" | "project.review") {
        return true;
    }
    super::telegram_menu::available(id)
        || super::harness_menu::available(id)
        || super::wizard_menu::available(id)
        || matches!(
            id,
            "checkpoint.save"
                | "checkpoint.save-open"
                | "checkpoint.open-here"
                | "checkpoint.quick"
                | "terminal.shell-above"
                | "terminal.shell-below"
                | "terminal.shell-left"
                | "terminal.shell-right"
                | "settings.interface"
                | "settings.runtime"
                | "settings.instance"
                | "settings.dashboard"
                | "settings.history"
                | "settings.memory"
                | "terminal.attach"
                | "terminal.watch"
                | "terminal.native"
                | "terminal.new-tab"
                | "terminal.organize"
                | "terminal.new"
                | "project.new"
                | "project.home-shell"
                | "workflow.new"
                | "terminal.fork"
                | "terminal.quick-fork"
                | "terminal.handoff"
                | "terminal.duplicate"
                | "terminal.pin"
                | "terminal.view"
                | "terminal.views"
                | "workspace.views"
                | "help.guide"
                | "system.update"
                | "help.reference"
                | "hooks.profile"
                | "hooks.adapter"
                | "hooks.all"
                | "hooks.reload"
                | "activity.events"
                | "activity.discovery"
                | "activity.health"
                | "instances.sources"
                | "armonia.plan"
                | "workspace.socket"
                | "terminal.focus"
                | "terminal.send"
                | "terminal.rename"
                | "terminal.interrupt"
                | "terminal.close"
                | "layout.save"
                | "layout.open"
        )
}
fn field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .into()
}
pub(super) fn place(pane: &Value) -> String {
    let labels: Vec<_> = ["session", "workspace_id", "tab_id", "window_id"]
        .iter()
        .filter_map(|k| pane[*k].as_str().filter(|s| !s.is_empty()))
        .collect();
    labels.join(" / ")
}
fn parse_placement(value: &str) -> (Placement, &str) {
    match value.split_once(':') {
        Some(("window", index)) => (Placement::Window, index),
        Some(("right", index)) => (Placement::Right, index),
        _ => (Placement::Split, value),
    }
}
#[derive(Clone, Copy, PartialEq)]
enum LocationUse {
    Launch,
    New,
    Viewer,
}
/// Indices only address the frozen, verified observations held by this dialog.
/// The UI uses terminal keys to draw the original tab, never labels for routing.
fn placement_options(
    panes: &[Value],
    here: bool,
    purpose: LocationUse,
) -> Result<(Vec<Value>, Vec<Value>)> {
    let mut locations = Vec::new();
    let mut options = Vec::new();
    for (i, p) in panes.iter().enumerate() {
        let key = serde_json::to_string(&crate::adapters::terminals::identity(p)?)
            .map_err(|_| "Invalid terminal identity")?;
        let title = tree::title(p, "");
        let place = place(p);
        let id = field(p, "pane_id");
        let local = here && i == 0;
        let native = p["backend"] == "native";
        let label = if local { "Here · " } else { "" };
        let how = if native { "auto" } else { "below" };
        locations.push(
            json!({"key":key,"id":id,"place":place,"title":title,"here":local,"native":native}),
        );
        options.push(json!([
            i.to_string(),
            format!("{label}{how} {id} · {title}"),
            place
        ]));
        if purpose != LocationUse::Viewer && !native {
            options.push(json!([
                format!("right:{i}"),
                format!("Right of {id} · {title}"),
                place
            ]));
        }
        if purpose == LocationUse::Launch && p["backend"] == "tmux" {
            options.push(json!([
                format!("window:{i}"),
                format!("New tmux window in {}", field(p, "session")),
                "Creates a new window, preserving the original terminal."
            ]));
        }
    }
    Ok((options, locations))
}
fn description(pane: &Value) -> String {
    format!(
        "{} · {} / {}",
        tree::title(pane, ""),
        field(pane, "session"),
        field(pane, "pane_id")
    )
}
pub(crate) fn reference(pane: &Value) -> Result<TerminalRef> {
    Ok(TerminalRef {
        label: tree::title(pane, ""),
        place: field(pane, "session"),
        ..crate::adapters::terminals::reference(pane)?
    })
}
fn host_pane(snapshot: &Value) -> Option<Value> {
    let herdr = std::env::var("HERDR_PANE_ID")
        .ok()
        .filter(|id| !id.is_empty());
    let tmux = std::env::var("TMUX_PANE").ok().filter(|id| !id.is_empty());
    snapshot["panes"]
        .as_array()?
        .iter()
        .find(|pane| {
            herdr.as_ref().is_some_and(|id| pane["pane_id"] == *id)
                || tmux.as_ref().is_some_and(|id| pane["pane_id"] == *id)
        })
        .cloned()
}
impl SessionMenu {
    pub fn pending(&self) -> bool {
        self.orchestration.pending()
            || self.project.pending()
            || self.pending.is_some()
            || self.wizard.pending()
            || self.workflows.pending()
            || self.harness.pending()
            || self.hooks.pending()
            || self.telegram.pending()
            || self.memory.pending()
            || self.dashboard.pending()
            || self.history.pending()
            || self.control.pending()
    }
    pub fn cancel(&mut self) {
        self.orchestration.cancel();
        self.project.cancel();
        self.telegram.cancel();
        self.memory.cancel();
        self.dashboard.cancel();
        self.history.cancel();
        self.control.cancel();
        self.hooks.cancel();
        self.harness.cancel();
        self.wizard.cancel();
        self.workflows.cancel();
        self.pending = None;
        self.view = None;
        self.spawn_anchor = None;
        self.quick_fork = false;
        self.catalog = Default::default();
        self.profile = Default::default();
    }
    fn dialog(
        &mut self,
        sequence: &mut u64,
        stage: Stage,
        mode: &'static str,
        title: &str,
        extra: Value,
    ) -> Result<Outcome> {
        *sequence = sequence.checked_add(1).ok_or("Dialog sequence exhausted")?;
        let mut frame =
            json!({"version":2,"kind":"dialog","id":sequence,"mode":mode,"title":title});
        if let Some(values) = extra.as_object() {
            frame.as_object_mut().unwrap().extend(values.clone());
        }
        let choices = frame["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row[0].as_str().map(str::to_owned))
            .collect();
        self.pending = Some(Pending {
            id: *sequence,
            mode,
            choices,
            stage,
        });
        Ok(Outcome {
            frames: vec![frame],
            ..Outcome::default()
        })
    }
    fn choose(
        &mut self,
        seq: &mut u64,
        stage: Stage,
        title: &str,
        options: Vec<Value>,
        description: &str,
    ) -> Result<Outcome> {
        self.dialog(
            seq,
            stage,
            "choose",
            title,
            json!({"options":options,"description":description}),
        )
    }
    fn output(&mut self, seq: &mut u64, title: &str, text: &str, refresh: bool) -> Result<Outcome> {
        self.dialog(
            seq,
            Stage::Output(refresh),
            "output",
            title,
            json!({"text":text}),
        )
    }
    fn input(&mut self, seq: &mut u64, stage: Stage, title: &str) -> Result<Outcome> {
        self.dialog(seq, stage, "input", title, json!({"secret":false}))
    }
    fn runtime_value(
        &mut self,
        seq: &mut u64,
        key: String,
        expected: Box<ControlConfig>,
        error: Option<&str>,
    ) -> Result<Outcome> {
        let setting = super::runtime_settings::SETTINGS
            .iter()
            .find(|s| s.key == key)
            .ok_or("Unknown local runtime setting")?;
        let super::interface_settings::Kind::Number { min, max } = setting.kind else {
            unreachable!()
        };
        let description = format!(
            "{}\nSaved value: {}. Enter a whole number from {min} to {max}.\nApplies to subsequent operations; existing terminals keep their current dimensions.{}",
            setting.description,
            expected.runtime.display(&key)?,
            error.map(|e| format!("\n{e}")).unwrap_or_default()
        );
        self.dialog(
            seq,
            Stage::RuntimeValue { key, expected },
            "input",
            setting.label,
            json!({"secret":false,"description":description}),
        )
    }
    fn interface_value(
        &mut self,
        seq: &mut u64,
        key: String,
        expected: Box<ControlConfig>,
        error: Option<&str>,
    ) -> Result<Outcome> {
        use super::interface_settings::{Kind, SETTINGS};
        let setting = SETTINGS
            .iter()
            .find(|s| s.key == key)
            .ok_or("Unknown interface setting")?;
        let mut description = format!(
            "{}\nSaved value: {}. Matching environment variables take precedence.\nChanges to startup splash or graphics detection apply on the next launch.",
            setting.description,
            expected.ui.display(&key)?
        );
        if let Some(error) = error {
            description.push_str(&format!("\n{error}"));
        }
        let options: Option<Vec<Value>> = match setting.kind {
            Kind::Toggle => Some(vec![
                json!(["on", "On", "Enable this setting"]),
                json!(["off", "Off", "Disable this setting"]),
            ]),
            Kind::Choice(choices) => Some(
                choices
                    .iter()
                    .map(|v| json!([v, v, setting.description]))
                    .collect(),
            ),
            Kind::Number { min, max } => {
                description.push_str(&format!("\nEnter a whole number from {min} to {max}."));
                None
            }
        };
        let stage = Stage::InterfaceValue { key, expected };
        match options {
            Some(options) => self.choose(seq, stage, setting.label, options, &description),
            None => self.dialog(
                seq,
                stage,
                "input",
                setting.label,
                json!({"secret":false,"description":description}),
            ),
        }
    }
    fn confirm(&mut self, seq: &mut u64, commit: Commit, label: &str) -> Result<Outcome> {
        self.choose(
            seq,
            Stage::Confirm(Box::new(commit)),
            "Confirm action",
            vec![
                json!(["cancel", "Cancel", "Leave everything as it is."]),
                json!(["yes", "Continue", label]),
            ],
            label,
        )
    }
    fn panes(&self) -> Vec<Value> {
        let mut ids = std::collections::HashSet::new();
        self.view
            .as_ref()
            .into_iter()
            .flat_map(|v| v.snapshot["panes"].as_array().into_iter().flatten())
            .filter(|p| !crate::adapters::pane_observations::conflicted(p))
            .filter(|p| crate::adapters::terminals::identity(p).is_ok_and(|id| ids.insert(id)))
            .cloned()
            .collect()
    }
    fn link_destinations(&self, pane: &Value) -> Vec<Value> {
        let mut seen = std::collections::BTreeSet::new();
        self.panes()
            .into_iter()
            .filter(|p| {
                p["backend"] == "tmux"
                    && p.get("socket") == pane.get("socket")
                    && p.get("session_id") != pane.get("session_id")
                    && p.get("window_id") != pane.get("window_id")
                    && seen.insert(field(p, "session_id"))
            })
            .collect()
    }
    fn picker_options(panes: &[Value]) -> Vec<Value> {
        panes
            .iter()
            .enumerate()
            .map(|(i, p)| json!([i.to_string(), tree::title(p, ""), description(p)]))
            .collect()
    }
    pub fn start<S: Source>(
        &mut self,
        action: &str,
        view: View,
        source: &mut S,
        config: &ControlConfig,
        seq: &mut u64,
    ) -> Result<Outcome> {
        if self.pending() {
            return Err("Finish the current dialog first".into());
        }
        if action == "workspace.orchestrate" {
            return self.orchestration.start(view, seq);
        }
        if action == "project.review" {
            return self.project.start(view, source, config, seq);
        }
        if super::telegram_menu::available(action) {
            if action == "telegram.route"
                && let Some(pane) = view.selected.as_ref()
            {
                return self.telegram.for_pane(pane, source, config, seq);
            }
            return self.telegram.start(action, source, config, seq);
        }
        if action == "settings.instance" || action == "workspace.socket" {
            return self.control.start(
                source,
                config,
                seq,
                if action == "workspace.socket" {
                    Some("tmux_sockets")
                } else {
                    None
                },
            );
        }
        if action == "settings.history" {
            return self.history.start(source, seq);
        }
        if action == "settings.dashboard" {
            return self.dashboard.start(source, seq);
        }
        if action == "settings.memory" {
            return self.memory.start(source, seq);
        }
        if action == "hooks.adapter" {
            return self.hooks.start(view, source, config, seq);
        }
        if action == "hooks.reload" {
            return self.hooks.reload(source, seq);
        }
        if action == "hooks.all" {
            return self.hooks.start_all(view, seq);
        }
        if action == "workflow.new" || action.starts_with("workflow:") {
            return self.workflows.start(action, view, seq);
        }
        if super::harness_menu::available(action) {
            return self.harness.start(action, seq);
        }
        if super::wizard_menu::available(action) {
            self.wizard.detected = source.detect_harnesses(config);
            return self.wizard.start(action, config, seq);
        }
        self.spawn_anchor = None;
        self.quick_fork = action == "terminal.quick-fork";
        self.catalog = Default::default();
        self.profile = Default::default();
        if matches!(
            action,
            "terminal.new"
                | "terminal.new-tab"
                | "terminal.organize"
                | "project.new"
                | "checkpoint.open-here"
                | "checkpoint.save-open"
                | "terminal.fork"
                | "terminal.quick-fork"
                | "terminal.handoff"
        ) || action.starts_with("checkpoint:")
        {
            self.catalog = source.launch_catalog()?;
        }
        self.view = Some(view);
        if action == "settings.runtime" {
            return self.choose(
                seq,
                Stage::RuntimeRoot(Box::new(config.clone())),
                "Terminals and discovery",
                super::runtime_settings::SETTINGS
                    .iter()
                    .map(|setting| {
                        Ok(json!([
                            setting.key,
                            format!(
                                "{} · {}",
                                setting.label,
                                config.runtime.display(setting.key)?
                            ),
                            format!("{} · {}", setting.group, setting.description)
                        ]))
                    })
                    .collect::<Result<Vec<_>>>()?,
                "Saved in this configuration. Review and confirm each change before it is applied.",
            );
        }
        if action == "settings.interface" {
            return self.choose(
                seq,
                Stage::InterfaceRoot(Box::new(config.clone())),
                "Interface settings",
                super::interface_settings::SETTINGS
                    .iter()
                    .map(|setting| {
                        Ok(json!([
                            setting.key,
                            format!("{} · {}", setting.label, config.ui.display(setting.key)?),
                            format!("{} · {}", setting.group, setting.description)
                        ]))
                    })
                    .collect::<Result<Vec<_>>>()?,
                "Saved in this configuration. Review and confirm each change before it is applied.",
            );
        }
        if let Some(harness) = action.strip_prefix("hooks:") {
            if harness == "status" {
                return self.output(
                    seq,
                    "Hook status",
                    "No verified hook observation is available. Refresh or inspect diagnostics.",
                    false,
                );
            }
            let row = self.view.as_ref().unwrap().health["hooks"]["tools"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| r["tool"] == harness))
                .ok_or("Unknown hook harness")?;
            let detail =
                super::dialog_text::format(row).map_err(|_| "Cannot format hook details")?;
            return self.choose(
                seq,
                Stage::HookTool(harness.into()),
                &format!("{harness} hooks"),
                {
                    let mut options = vec![
                        json!([
                            "details",
                            "Details",
                            "Inspect registration and capability evidence"
                        ]),
                        json!([
                            "remove",
                            "Remove managed installation",
                            "Review an unchanged installation receipt; preserve manual edits"
                        ]),
                        json!([
                            "install",
                            "Install or update",
                            "Select a verified live conversation and review native profile changes"
                        ]),
                    ];
                    if ["claude", "codex", "grok"].contains(&harness) {
                        options.push(json!([
                            "herdr",
                            "Herdr integration",
                            "Inspect the configured profile and review Herdr's hook installer"
                        ]));
                    }
                    options
                },
                &detail,
            );
        }
        if let Some(key) = action.strip_prefix("switch:") {
            let (id, option) = key.split_once(':').ok_or("Unknown hook switch")?;
            if ![
                "telegram_delivery",
                "telegram_progress",
                "notifications",
                "hindsight",
            ]
            .contains(&option)
            {
                return Err("Unknown hook switch".into());
            }
            let value = self.view.as_ref().unwrap().health["hooks"]["registrations"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| r["id"] == id))
                .ok_or("Hook registration disappeared")?;
            let registration: super::hook_runtime::Registration =
                serde_json::from_value(value.clone()).map_err(|_| "Invalid hook registration")?;
            let enabled = value["options"][option]
                .as_bool()
                .ok_or("Unknown hook option")?;
            return self.choose(
                seq,
                Stage::HookSwitch(Box::new(registration), option.into()),
                "Confirm hook switch",
                vec![
                    json!(["cancel", "Cancel", "Keep the current setting"]),
                    json!(["yes", "Change", "Apply only to the reviewed registration"]),
                ],
                &format!(
                    "{} {option} for {id}. Recipient and memory configuration remain explicit.",
                    if enabled { "Disable" } else { "Enable" }
                ),
            );
        }
        if action == "goal:" {
            let goals = self.view.as_ref().unwrap().health["hooks"]["goals"]
                .as_array()
                .ok_or("Goal observation unavailable")?
                .clone();
            if goals.is_empty() {
                return self.output(seq,"Goal loop","No saved goals. Set a goal through an authorized Telegram conversation; release it here after reviewing its identity.",false);
            }
            let options = goals
                .iter()
                .enumerate()
                .map(|(i, g)| json!([i.to_string(), g["name"], g["directive"]]))
                .collect();
            return self.choose(
                seq,
                Stage::GoalSelect(goals),
                "Release a goal",
                options,
                "Releasing lets this exact conversation stop after its current turn.",
            );
        }
        if action.starts_with("armonia:") || action.starts_with("instance:") {
            let Answer::Text(text) = source.session(config, Request::Report(action.into()))? else {
                return Err("Invalid detail response".into());
            };
            return self.output(seq, "Instance details", &text, false);
        }
        if [
            "help.guide",
            "system.update",
            "help.reference",
            "hooks.profile",
            "activity.events",
            "activity.discovery",
            "activity.health",
            "instances.sources",
            "armonia.plan",
        ]
        .contains(&action)
        {
            let title = registry::builtin()
                .action(action)
                .map(|a| a.title.clone())
                .unwrap_or_else(|| action.into());
            let text = match action {
                "help.guide" => "Navigate with Tab or number keys; arrows select, Enter opens an action, Esc cancels. Ctrl+P searches commands. Workspaces groups servers, sessions, windows and exact terminals. Left/Right folds the tree. F2 opens pane actions, F3 toggles Focus, F4 opens Desk, and F5 saves a private checkpoint with visible output. [ and ] switch layouts. Right click opens pane actions.\n\nSelect a terminal: a attaches, w watches, c saves a checkpoint, f forks, d duplicates its view, p pins. L saves the current layout. Ctrl+] then D detaches; the terminal keeps running. q checks for updates before exiting without stopping agents. Options → Application → Check for updates (Ctrl+U) checks on demand.\n\nSetup imports private configuration or starts fresh. Review dependency changes before installation. Account sign-in belongs to each native harness. Checkpoint resume/fork depends on the installed harness capabilities; cross-harness handoff supplies context to a new session. A duplicate view shares the original terminal.\n\nAvailable actions depend on the selected terminal backend and harness. Submitted operations are not proof of completed work. Configuration and credentials are stored privately.".into(),
                "hooks.profile" => {
                    let roster=super::hook_install::capabilities().iter().map(|cap|format!("{} · {}\n{}\n{}",cap.harness,if cap.installable{"native profile installation available"}else{"installation unavailable"},cap.integration,cap.reference)).collect::<Vec<_>>().join("\n\n");
                    format!("Native hook profiles\n\nTelegram delivery publishes final responses. Progress reports tool activity. Notifications report attention and permission events. Optional Hindsight queues memory work. Exact process, conversation and terminal identities are verified for each registration. Hook installation preserves unrelated handlers and requires review; goal continuation is enabled only by adapters with a tested native continuation contract.\n\n{roster}")
                }
                "help.reference" => include_str!("../../../../docs/COMMANDS.md").into(),
                "activity.discovery" => {
                    let view=self.view.as_ref().unwrap();
                    let mut entries=[&view.snapshot["errors"], &view.health["errors"]].into_iter().flat_map(|v|v.as_array().into_iter().flatten()).collect::<Vec<_>>();
                    if view.health["display_warning"].as_str().is_some_and(|text|!text.is_empty()) { entries.push(&view.health["display_warning"]); }
                    if view.health["projection_warning"].as_str().is_some_and(|text|!text.is_empty()) { entries.push(&view.health["projection_warning"]); }
                    entries.extend(view.health["layout_warnings"].as_array().into_iter().flatten());
                    for warning in view.health["observation_warnings"].as_array().into_iter().flatten() {
                        if !entries.iter().any(|entry|*entry==warning || entry.get("error")==Some(warning)) {entries.push(warning);}
                    }
                    if entries.is_empty() { "No discovery warnings in the latest snapshot.".into() } else { super::dialog_text::format(&entries).map_err(|_|"Cannot format discovery warnings")? }
                }
                _ => {
                    let Answer::Text(text)=source.session(config,Request::Report(action.into()))? else {return Err("Invalid report response".into());};
                    text
                }
            };
            return self.output(seq, &title, &text, false);
        }
        if action == "project.home-shell" {
            use crate::core::identity::Backend;
            let view = self.view.as_ref().unwrap();
            let panes = view.snapshot["panes"]
                .as_array()
                .ok_or("Refresh terminal inventory first")?;
            let (backend, anchor) = match &view.selected {
                Some(pane) if !crate::adapters::pane_observations::conflicted(pane) => {
                    let backend = crate::adapters::terminals::identity(pane)?.backend;
                    let anchor = (backend != Backend::Native).then(|| pane.clone());
                    (backend, anchor)
                }
                None if view.node.is_empty()
                    && panes.is_empty()
                    && config.discovery.native_enabled() =>
                {
                    (Backend::Native, None)
                }
                _ => return Err("Select a live workspace, or press n to choose a server.".into()),
            };
            // Resolve home on the backend, including over SSH. Never inherit
            // a pane's working directory or a harness-specific project path.
            let home = std::env::home_dir()
                .filter(|p| p.is_absolute() && p.is_dir())
                .ok_or("Home directory unavailable. Press n to choose a folder.")?;
            let labels = panes
                .iter()
                .flat_map(|pane| {
                    ["session", "workspace_id", "workspace_label"]
                        .into_iter()
                        .filter_map(move |key| pane[key].as_str())
                })
                .chain(
                    view.snapshot["workspaces"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|workspace| workspace["label"].as_str()),
                )
                .collect::<std::collections::HashSet<_>>();
            let name = (1..=labels.len() + 1)
                .map(|i| format!("shell-{i}"))
                .find(|name| !labels.contains(name.as_str()))
                .ok_or("No available shell name")?;
            return self.commit(
                Commit::Workspace(Box::new(WorkspaceRequest::Create {
                    backend,
                    anchor,
                    name,
                    cwd: home.to_str().ok_or("Home directory must be UTF-8")?.into(),
                    tool: "shell".into(),
                })),
                source,
                config,
                seq,
            );
        }
        if action == "project.new" {
            return self.choose(
                seq,
                Stage::ProjectBackend,
                "New shell or workspace",
                vec![
                    json!([
                        "native",
                        "Daedalus native terminal",
                        "Built in; start a shell or agent without tmux or Herdr."
                    ]),
                    json!(["tmux", "tmux session", "New project on a tmux server"]),
                    json!([
                        "herdr",
                        "Herdr workspace",
                        "New workspace on a running Herdr server"
                    ]),
                ],
                "",
            );
        }
        if action == "workspace.views" {
            let view = self.view.as_ref().unwrap();
            let topology = tree::Tree::build(
                &view.snapshot,
                &view.health,
                &tree::ProjectionContext {
                    runtime: config.runtime.clone(),
                    checkpoint_matches: config.ui.checkpoint_matches,
                    ..tree::ProjectionContext::default()
                },
            );
            let (mut text, limited) = topology.outline(
                (config.runtime.discovery_frame_limit_bytes as usize).saturating_sub(4096),
            );
            if limited {
                text.push_str("\n\nHierarchy display is incomplete; review Terminal display size limit or narrow discovery scope.");
            }
            if topology.relationships_limited {
                text.push_str("\n\n");
                text.push_str(super::tree_relations::WARNING);
            }
            for warning in topology
                .layout_warnings
                .into_iter()
                .chain(topology.observation_warnings)
            {
                text.push_str("\n\n");
                text.push_str(warning);
            }
            return self.output(seq, "Workspace hierarchy", &text, false);
        }
        if let Some(key) = action.strip_prefix("checkpoint:") {
            return self.checkpoint_menu(key, source, config, seq);
        }
        if action == "layout.open" {
            let names = self
                .view
                .as_ref()
                .unwrap()
                .layouts
                .layouts
                .keys()
                .cloned()
                .collect::<Vec<_>>();
            if names.is_empty() {
                return self.output(
                    seq,
                    "Saved layouts",
                    "No saved layouts yet. Use Save current layout or L to keep an arrangement.",
                    false,
                );
            }
            let options = names
                .iter()
                .map(|name| {
                    json!([
                        name,
                        name,
                        "Restore its view, panes, workspace halves and preferences."
                    ])
                })
                .collect();
            return self.choose(
                seq,
                Stage::PickLayout(names),
                "Open saved layout",
                options,
                "Opening a layout changes the dashboard; it never restarts terminals.",
            );
        }
        if let Some(name) = action.strip_prefix("layout:") {
            return self.layout_menu(name, seq);
        }
        if action == "layout.save" {
            return self.input(seq, Stage::LayoutName, "Name this layout");
        }
        if let Some(key) = action.strip_prefix("unpin:") {
            let mut layouts = self.view.as_ref().unwrap().layouts.clone();
            let before = layouts.current.pins.len();
            layouts.current.pins.retain(|r| r.key() != key);
            if before == layouts.current.pins.len() {
                return Err("That pin was already removed".into());
            }
            source.save_layouts(&layouts)?;
            return Ok(Outcome {
                layouts: Some(layouts),
                message: "Pin removed; no terminal was touched".into(),
                ..Outcome::default()
            });
        }
        let view = self.view.as_ref().unwrap();
        if action == view.node {
            if let Some(key) = view.checkpoint.clone() {
                return self.checkpoint_menu(&key, source, config, seq);
            }
            let pane = view.selected.clone().ok_or("Select a terminal")?;
            let actions = registry::builtin().terminal_actions();
            let options: Vec<_> = actions
                .iter()
                .map(|a| {
                    json!([
                        a.id,
                        a.title,
                        if available(&a.id) {
                            a.note.clone()
                        } else {
                            format!("{} · Not available for this operation", a.note)
                        }
                    ])
                })
                .collect();
            let icons: Vec<_> = actions.iter().map(|a| a.icon.clone()).collect();
            return self.dialog(
                seq,
                Stage::Terminal(pane.clone()),
                "choose",
                &tree::title(&pane, ""),
                json!({"options":options,"icons":icons,"description":"Choose what to do with this terminal."}),
            );
        }
        if !available(action) {
            return Err("This action is unsupported by this operation".into());
        }
        if matches!(action, "terminal.new" | "terminal.shell-below")
            && view.selected.is_none()
            && self.panes().is_empty()
        {
            let request = WorkspaceRequest::Create {
                backend: crate::core::identity::Backend::Native,
                anchor: None,
                name: "Workspace".into(),
                cwd: config.agent_home.clone(),
                tool: "shell".into(),
            };
            return if action == "terminal.new" {
                self.workspace_tool(seq, request)
            } else {
                self.workspace_confirm(seq, request)
            };
        }
        if action == "terminal.new"
            && view.selected.is_none()
            && let Some(pane) =
                host_pane(&view.snapshot).or_else(|| self.panes().into_iter().next())
        {
            return self.for_pane(action, pane, source, config, seq);
        }
        if let Some(pane) = view.selected.clone() {
            self.for_pane(action, pane, source, config, seq)
        } else {
            let panes = self.panes();
            if panes.is_empty() {
                return Err("No live terminals available".into());
            }
            let options = Self::picker_options(&panes);
            self.choose(
                seq,
                Stage::Pick {
                    action: action.into(),
                    panes,
                },
                "Choose a terminal",
                options,
                "",
            )
        }
    }
    fn layout_menu(&mut self, name: &str, seq: &mut u64) -> Result<Outcome> {
        if !self
            .view
            .as_ref()
            .unwrap()
            .layouts
            .layouts
            .contains_key(name)
        {
            return Err("Saved layout changed or was removed; refresh and choose again".into());
        }
        self.choose(
            seq,
            Stage::Layout(name.into()),
            &format!("Layout “{name}”"),
            vec![
                json!([
                    "open",
                    "Open",
                    "Restore its view, pinned terminals and focus."
                ]),
                json!([
                    "delete",
                    "Delete",
                    "Remove the saved layout; terminals are unaffected."
                ]),
            ],
            "",
        )
    }
    fn checkpoint_menu<S: Source>(
        &mut self,
        key: &str,
        source: &mut S,
        config: &ControlConfig,
        seq: &mut u64,
    ) -> Result<Outcome> {
        let Answer::Saved(row) = source.session(config, Request::Load(key.into()))? else {
            return Err("Invalid checkpoint response".into());
        };
        self.checkpoint_options(row, seq)
    }
    fn checkpoint_options(&mut self, row: CheckpointRow, seq: &mut u64) -> Result<Outcome> {
        let title = row.checkpoint.name.clone();
        let mut options = vec![json!([
            "details",
            "View saved ID and source",
            "Show the full session ID, project, profile, and context path."
        ])];
        if !row.checkpoint.sid.is_empty() {
            options.extend([
                json!([
                    "fork",
                    "Fork into a new pane",
                    "Create an independent native session from the saved history."
                ]),
                json!([
                    "resume",
                    "Resume in a new pane",
                    "Reopen the original session; shares its native history."
                ]),
            ]);
        }
        if !row.checkpoint.context_file.is_empty() {
            options.push(json!([
                "handoff",
                "Continue in another harness",
                "Start a new session using the saved terminal excerpt."
            ]));
        }
        options.push(json!([
            "remove",
            "Remove saved reference",
            "Native session history and terminals are unaffected."
        ]));
        self.choose(seq,Stage::Checkpoint(row),&title,options,"Choose how to open this checkpoint. Native IDs belong to their original harness; context-only checkpoints use a handoff.")
    }
    fn preset_options(&self, installed: Option<&[&str]>) -> Vec<Value> {
        self.catalog
            .presets
            .iter()
            .enumerate()
            .filter(|(_, p)| installed.is_none_or(|tools| tools.contains(&p.harness.as_str())))
            .map(|(i, p)| {
                json!([
                    format!("preset:{i}"),
                    p.name,
                    format!("{} · configured launcher", p.harness)
                ])
            })
            .collect()
    }
    fn select_tool(&mut self, value: &str) -> Result<String> {
        if let Some(index) = value.strip_prefix("preset:") {
            let preset = self
                .catalog
                .presets
                .get(index.parse::<usize>().map_err(|_| "Invalid preset")?)
                .ok_or("Missing preset")?
                .clone();
            let tool = preset.harness.clone();
            self.profile.preset = Some(preset);
            Ok(tool)
        } else {
            Ok(value.to_owned())
        }
    }
    fn review_agent(
        &mut self,
        seq: &mut u64,
        commit: Commit,
        mut description: String,
        tool: &str,
    ) -> Result<Outcome> {
        if tool == "claude" && self.catalog.claude_full {
            self.profile.claude_full = true;
            description.push_str(
                "\nClaude full access · --dangerously-skip-permissions (no approval prompts)",
            );
        }
        if let Some(preset) = &self.profile.preset {
            description.push_str(&format!(
                "\nLaunch profile: {} · {}",
                preset.name,
                preset.program.display()
            ));
        }
        if !matches!(tool, "codex" | "claude") || self.catalog.pins.is_empty() {
            return self.confirm(seq, commit, &description);
        }
        let current = self
            .spawn_anchor
            .as_ref()
            .and_then(|p| p["foreground_display"]["agent"].as_str());
        if self.quick_fork {
            if let Some(key) = current
                && let Some(pin) = self.catalog.pins.get(key)
            {
                description.push_str(&format!("\nIdentity: {}", pin.display_name));
                self.profile.identity = Some((key.into(), pin.clone()));
            } else {
                description.push_str("\nIdentity: harness default");
            }
            return self.confirm(seq, commit, &description);
        }
        let mut options = vec![json!([
            "none",
            "Harness default",
            "Do not add an identity file"
        ])];
        for (key, pin) in &self.catalog.pins {
            let item = json!([
                format!("pin:{key}"),
                pin.display_name,
                format!("{} · pinned instructions", tool)
            ]);
            if Some(key.as_str()) == current {
                options.insert(0, item)
            } else {
                options.push(item)
            }
        }
        self.choose(
            seq,
            Stage::Identity(Box::new(commit), description),
            "Choose agent identity",
            options,
            "Applies only to this launch. Account credentials and native history stay separate.",
        )
    }
    fn workspace_tool(&mut self, seq: &mut u64, request: WorkspaceRequest) -> Result<Outcome> {
        let mut options = vec![json!([
            "shell",
            "Shell only",
            "A plain terminal; start any tool in it later."
        ])];
        options.extend(self.preset_options(None));
        options.extend(crate::adapters::harnesses::tools().map(|tool| {
            json!([
                tool.id,
                tool.name,
                "Requires an installed native executable; verified before any terminal is created."
            ])
        }));
        self.choose(
            seq,
            Stage::WorkspaceTool(Box::new(request)),
            "Start a shell or AI tool",
            options,
            "Shell opens in your project directory. AI tools use their configured account directory; sign in through the tool if needed.",
        )
    }
    fn workspace_confirm(&mut self, seq: &mut u64, request: WorkspaceRequest) -> Result<Outcome> {
        let description = request.description();
        self.confirm(seq, Commit::Workspace(Box::new(request)), &description)
    }
    fn for_pane<S: Source>(
        &mut self,
        action: &str,
        pane: Value,
        source: &mut S,
        config: &ControlConfig,
        seq: &mut u64,
    ) -> Result<Outcome> {
        match action {
            "telegram.route"=>self.telegram.for_pane(&pane,source,config,seq),
            "checkpoint.quick" => {
                let name = format!("Quick {}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "Invalid system time")?.as_secs());
                let answer = source.session(config, Request::Save { pane, request: SaveRequest { name, sid: String::new(), include_output: true } })?;
                let message = match answer {
                    Answer::Saved(row) => format!("Checkpoint saved: {}", row.checkpoint.name),
                    Answer::Text(text) => text,
                    _ => return Err("Unexpected checkpoint response".into()),
                };
                Ok(Outcome { refresh: true, message, ..Outcome::default() })
            }
            "checkpoint.save" | "checkpoint.save-open" => {
                let open_after = action == "checkpoint.save-open";
                if open_after { self.spawn_anchor = Some(pane.clone()); }
                self.input(seq, Stage::SaveName {pane,open_after}, "Name this checkpoint")
            }
            "checkpoint.open-here" => {
                let view = self.view.as_ref().ok_or("Missing checkpoint view")?;
                let rows = view.health["checkpoints"].as_array().into_iter().flatten()
                    .filter_map(|value| serde_json::from_value::<CheckpointRow>(value.clone()).ok())
                    .collect::<Vec<_>>();
                if rows.is_empty() { return Err("No saved checkpoints available. Save a checkpoint first, then refresh.".into()); }
                self.spawn_anchor = Some(pane);
                let options = rows.iter().map(|row| json!([row.key, row.checkpoint.name,
                    format!("{} · {}",row.checkpoint.harness,if row.checkpoint.sid.is_empty(){"context handoff"}else{"native session"})])).collect();
                self.choose(seq,Stage::ChooseCheckpoint(rows.into_iter().map(|r|r.key).collect()),"Open saved checkpoint here",options,"Choose a checkpoint, then fork, resume or hand off into a NEW pane. Your clicked pane stays running.")
            }
            "terminal.shell-above"|"terminal.shell-below"|"terminal.shell-left"|"terminal.shell-right" => {
                let direction=action.strip_prefix("terminal.shell-").ok_or("Missing split direction")?;
                let answer=source.session(config,Request::Workspace(Box::new(WorkspaceRequest::Organize {pane,operation:format!("split-{direction}"),label:String::new(),tool:"shell".into()})))?;
                let Answer::Receipt(receipt)=answer else {return Err("Unexpected shell creation response".into())};
                let open_terminal=if receipt.state==crate::adapters::terminal_actions::ReceiptState::Unconfirmed{None}else{receipt.terminal};
                Ok(Outcome { open_terminal,refresh:true,message:receipt.message,..Outcome::default() })
            }
            "terminal.attach" | "terminal.watch" => {
                let mode = if action == "terminal.attach" {
                    AttachMode::Control
                } else {
                    AttachMode::Observe
                };
                let Answer::Frame(plan) = source.session(
                    config,
                    Request::Attach {
                        pane,
                        mode,
                        node: self.view.as_ref().unwrap().node.clone(),
                    },
                )?
                else {
                    return Err("Invalid attach response".into());
                };
                Ok(Outcome {
                    frames: vec![json!({"version":2,"kind":"attach","plan":plan})],
                    ..Outcome::default()
                })
            }
            "terminal.views" => {
                let identity = crate::adapters::terminals::identity(&pane)?;
                let panes = self.view.as_ref().unwrap().snapshot["panes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|candidate| {
                        crate::adapters::terminals::identity(candidate)
                            .is_ok_and(|actual| actual == identity)
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                if panes.is_empty() {
                    return Err("No exact linked views remain".into());
                }
                self.choose(
                    seq,
                    Stage::LinkedViews(panes.clone()),
                    "Open a linked view",
                    Self::picker_options(&panes),
                    "These views share one terminal process.",
                )
            }
            "terminal.new" => {
                let panes=self.placement_panes(Some(&pane))?;
                let (options,locations)=placement_options(&panes,true,LocationUse::New)?;
                self.dialog(seq,Stage::NewDestination(panes),"choose","Choose pane location",json!({"options":options,"locations":locations}))
            }
            "terminal.new-tab" => {
                if !matches!(field(&pane, "backend").as_str(), "herdr" | "tmux") {
                    return Err("This backend does not support tabs".into());
                }
                self.input(seq, Stage::OrganizeLabel { pane, operation: "new-group".into() }, "New tab name")
            }
            "terminal.organize" => {
                let mut options = vec![
                    json!(["rename-project", "Rename project", "Change its workspace or session name."]),
                    json!(["rename-group", "Rename tab", "Change its tab or window label."]),
                    json!(["new-group", "New tab", "Open another tab or window in this project."]),
                    json!(["close-group", "Close tab", "Affects every terminal in the tab."]),
                    json!(["close-project", "Close project", "Affects all terminals and shared views of this project."]),
                ];
                if field(&pane, "backend") == "native" {
                    options = vec![
                        json!(["rename-project", "Move terminal to a project", "Change this terminal's project name; other terminals stay where they are."]),
                    ];
                } else if field(&pane, "backend") == "tmux" {
                    options.push(json!(["unlink-group", "Remove this session's link", "For a tmux window linked into several sessions; it keeps running in the others."]));
                }
                self.choose(seq, Stage::Organize(pane), "Organize project", options, "")
            }
            "terminal.native"=>self.confirm(seq,Commit::Native(pane),"Open this terminal in its native client. F11 or Ctrl+] then D returns to Daedalus; the original process stays running."),
            "terminal.view" => {
                let text = source.preview(&pane, 120)?;
                self.output(seq, &description(&pane), &text, false)
            }
            "terminal.pin" => {
                let mut layouts = self.view.as_ref().unwrap().layouts.clone();
                let pinned = layouts.toggle_pin(reference(&pane)?)?;
                source.save_layouts(&layouts)?;
                Ok(Outcome {
                    layouts: Some(layouts),
                    message: if pinned {
                        "Terminal pinned to Tiles"
                    } else {
                        "Terminal unpinned"
                    }
                    .into(),
                    ..Outcome::default()
                })
            }
            "terminal.send" | "terminal.rename" => self.input(
                seq,
                Stage::Text {
                    pane,
                    rename: action == "terminal.rename",
                },
                if action == "terminal.rename" {
                    "New terminal name"
                } else {
                    "Text or command to send"
                },
            ),
            "terminal.focus" | "terminal.interrupt" | "terminal.close" => {
                let operation = match action {
                    "terminal.focus" => Action::Focus,
                    "terminal.interrupt" => Action::Interrupt,
                    _ => Action::Close,
                };
                let label = format!(
                    "{} {}",
                    match action {
                        "terminal.focus" => "Switch to",
                        "terminal.interrupt" => "Interrupt",
                        _ => "Close",
                    },
                    description(&pane)
                );
                self.confirm(
                    seq,
                    Commit::Terminal {
                        pane,
                        action: operation,
                    },
                    &label,
                )
            }
            "terminal.quick-fork" | "terminal.fork" | "terminal.handoff" => {
                let Answer::Live {
                    checkpoint: row,
                    source: pane,
                } = source.session(
                    config,
                    Request::Live(pane),
                )?
                else {
                    return Err("Invalid live session response".into());
                };
                self.spawn_anchor = Some(pane.clone());
                if action == "terminal.quick-fork" && !row.sid.is_empty() {
                    return self.quick_launch(row,pane,source,config,seq);
                }
                self.quick_fork = false;
                if action == "terminal.handoff" {
                    return self.targets(source,config,seq, row, None, Some(pane));
                }
                let mut options = Vec::new();
                if row.sid.is_empty() {
                    options.push(json!(["retry","Check again for this session","No verified session yet. Recheck this pane without launching anything."]));
                } else {
                    options.push(json!([
                        "fork",
                        format!("Native fork in {}", row.harness),
                        "Choose a license and destination for an independent session."
                    ]));
                    options.push(json!(["quick","Quick fork here","Use this profile and split below this pane where supported. Review before launch."]));
                }
                options.push(json!([
                    "handoff",
                    "Context handoff to another tool",
                    "Not a native fork: a new session reads a private excerpt of this terminal."
                ]));
                self.choose(seq,Stage::Fork{pane:pane.clone(),checkpoint:row},&format!("Fork {}",description(&pane)),options,"A fork is a separate agent process. To show this same terminal elsewhere, use Duplicate view.")
            }
            "terminal.duplicate" => {
                let mut options = vec![
                    json!([
                        "viewer",
                        "Open a viewer pane beside another terminal",
                        "Closing it closes only the view."
                    ]),
                    json!([
                        "pin",
                        "Pin it in Daedalus Tiles",
                        "A Daedalus view only; nothing changes in the terminal."
                    ]),
                ];
                // Native Herdr cannot currently create a second attach client
                // on Windows. Keep Watch/Tiles available without a dead-end plan.
                if (cfg!(windows) && field(&pane, "backend") == "herdr")
                    || field(&pane, "backend") == "native"
                {
                    options.retain(|option| option[0] != "viewer");
                }
                if field(&pane, "backend") == "tmux" {
                    if !self.link_destinations(&pane).is_empty() {
                        options.insert(
                            0,
                            json!([
                                "link",
                                "Link its window into another tmux session",
                                "Same tmux server only. The whole window appears in both sessions."
                            ]),
                        );
                    }
                    if pane["window_linked"] == "1" {
                        options.push(json!([
                            "unlink",
                            "Close this window link",
                            "The shared window keeps running."
                        ]));
                    }
                }
                self.choose(
                    seq,
                    Stage::Duplicate(pane.clone()),
                    &format!("Duplicate view of {}", description(&pane)),
                    options,
                    if field(&pane, "backend") == "native" {
                        "Use Watch in another Daedalus window for a second view of this terminal. Pinning also keeps it visible in Tiles."
                    } else {
                        "Same process, not a new agent (use Fork for that)."
                    },
                )
            }
            _ => Err("This terminal action is not available".into()),
        }
    }
    fn placement_panes(&self, anchor: Option<&Value>) -> Result<Vec<Value>> {
        let mut panes = self.panes();
        if let Some(anchor) = anchor {
            let expected = crate::adapters::terminals::identity(anchor)?;
            let index = panes
                .iter()
                .position(|p| {
                    crate::adapters::terminals::identity(p).is_ok_and(|id| id == expected)
                })
                .ok_or(
                    "The clicked destination pane changed. Refresh and choose a destination again.",
                )?;
            // A linked tmux window can appear in more than one session.
            // Keep the selected view rather than the first inventory occurrence.
            if crate::adapters::pane_observations::conflicted(anchor) {
                return Err("Ambiguous destination".into());
            }
            panes.remove(index);
            panes.insert(0, anchor.clone());
        }
        if panes.is_empty() {
            return Err("No live destination terminals".into());
        }
        Ok(panes)
    }
    fn quick_launch<S: Source>(
        &mut self,
        row: Checkpoint,
        pane: Value,
        source: &mut S,
        config: &ControlConfig,
        seq: &mut u64,
    ) -> Result<Outcome> {
        self.quick_fork = true;
        self.match_preset(&row);
        let target = row.harness.clone();
        self.destinations(
            (row, None, Operation::NativeFork, Some(pane)),
            &target,
            source,
            config,
            seq,
            None,
        )
    }
    fn destinations<S: Source>(
        &mut self,
        selection: (Checkpoint, Option<String>, Operation, Option<Value>),
        target: &str,
        source: &mut S,
        config: &ControlConfig,
        seq: &mut u64,
        license: Option<super::fork_licenses::Choice>,
    ) -> Result<Outcome> {
        let (checkpoint, key, operation, source_pane) = selection;
        let Answer::Capabilities(capabilities) =
            source.session(config, Request::Capabilities(target.into()))?
        else {
            return Err("Invalid capability response".into());
        };
        let supported = match operation {
            Operation::Resume => capabilities.resume,
            Operation::NativeFork => capabilities.native_fork,
            Operation::Handoff => capabilities.handoff,
        };
        if !supported {
            return Err("Installed harness does not advertise this capability".into());
        }
        let panes = self.placement_panes(self.spawn_anchor.as_ref())?;
        if self.quick_fork {
            let parent = panes.into_iter().next().ok_or("Missing source pane")?;
            if self.spawn_anchor.is_none() || operation != Operation::NativeFork {
                return Err("Quick fork needs the original live terminal".into());
            }
            return self.review_launch(
                seq,
                Launch {
                    checkpoint,
                    key,
                    operation,
                    target: capabilities,
                    parent,
                    source: source_pane,
                    placement: Placement::Split,
                    license,
                },
            );
        }
        let (options, locations) =
            placement_options(&panes, self.spawn_anchor.is_some(), LocationUse::Launch)?;
        self.dialog(
            seq,
            Stage::Destination {
                checkpoint,
                key,
                operation,
                target: capabilities,
                source: source_pane,
                panes,
                license,
            },
            "choose",
            "Choose pane location",
            json!({"options":options,"locations":locations}),
        )
    }
    fn review_launch(&mut self, seq: &mut u64, launch: Launch) -> Result<Outcome> {
        let action = match launch.operation {
            Operation::Resume => "Resume",
            Operation::NativeFork => "Fork",
            Operation::Handoff => "Hand off",
        };
        let how = match launch.placement {
            Placement::Window => "tmux window in",
            Placement::Right => "split pane right of",
            Placement::Split if launch.parent["backend"] == "native" => "auto-tiled pane in",
            Placement::Split => "split pane below",
        };
        let tool = launch.target.harness.clone();
        let mut label = format!(
            "{action} “{}” with {tool} in a NEW {how} {} · {}. This launches the AI tool.",
            launch.checkpoint.name,
            place(&launch.parent),
            field(&launch.parent, "pane_id")
        );
        if launch.operation == Operation::NativeFork {
            label.push_str(&format!("\nSource session: {}", launch.checkpoint.sid));
            if let Some(model) = launch
                .source
                .as_ref()
                .and_then(|p| p["foreground_display"]["model"].as_str())
            {
                label.push_str(&format!("\nSource model: {model}"));
            }
        }
        if let Some(choice) = &launch.license {
            label.push_str(&format!("\nLicense: {}\nNative profile: {}\nThe selected conversation history is copied to this profile. The source profile and saved checkpoint are retained.",choice.name,choice.home.display()));
        }
        self.review_agent(seq, Commit::Launch(Box::new(launch)), label, &tool)
    }
    fn match_preset(&mut self, checkpoint: &Checkpoint) {
        self.profile.preset = self
            .catalog
            .presets
            .iter()
            .find(|p| {
                p.harness == checkpoint.harness
                    && p.history
                        .iter()
                        .any(|root| root == std::path::Path::new(&checkpoint.profile))
            })
            .cloned();
    }
    fn fork_license<S: Source>(
        &mut self,
        selection: (Checkpoint, Option<String>, Operation, Option<Value>),
        source: &mut S,
        config: &ControlConfig,
        seq: &mut u64,
    ) -> Result<Outcome> {
        if selection.2 != Operation::Handoff {
            self.match_preset(&selection.0);
        }
        if self.profile.preset.is_some()
            || selection.2 != Operation::NativeFork
            || selection.0.harness != "codex"
        {
            let target = selection.0.harness.clone();
            return self.destinations(selection, &target, source, config, seq, None);
        }
        let Answer::Licenses(choices) =
            source.session(config, Request::Licenses("codex".into()))?
        else {
            return Err("Invalid native license response".into());
        };
        let mut options = vec![json!([
            "current",
            "Keep current profile",
            "Retains the source profile and current routing."
        ])];
        options.extend(
            choices
                .iter()
                .enumerate()
                .map(|(index, choice)| json!([index.to_string(), choice.name, choice.home])),
        );
        let (checkpoint, key, _, source_pane) = selection;
        self.choose(seq,Stage::License{checkpoint,key,source:source_pane,choices},"Fork with which license?",options,
            "A named license uses its native profile and retains the conversation history. Configure names and home directories in codex-licenses.json, or select another catalog with CODEX_LICENSE_FILE.")
    }
    fn targets<S: Source>(
        &mut self,
        backend: &mut S,
        config: &ControlConfig,
        seq: &mut u64,
        checkpoint: Checkpoint,
        key: Option<String>,
        source: Option<Value>,
    ) -> Result<Outcome> {
        let Answer::HandoffTargets(tools) = backend.session(config, Request::HandoffTargets)?
        else {
            return Err("Invalid harness discovery response".into());
        };
        if tools.is_empty() {
            return Err("Install a harness with context handoff support to continue".into());
        }
        let mut options = self.preset_options(Some(&tools));
        options.extend(
            tools
                .iter()
                .map(|h| json!([h, h, "New session using a private terminal excerpt"])),
        );
        self.choose(
            seq,
            Stage::Target {
                checkpoint,
                key,
                source,
            },
            "Continue with",
            options,
            "",
        )
    }
    pub fn reply<S: Source>(
        &mut self,
        request: &Value,
        source: &mut S,
        config: &ControlConfig,
        seq: &mut u64,
    ) -> Result<Outcome> {
        if self.orchestration.pending() {
            return self.orchestration.reply(request, source, config, seq);
        }
        if self.project.pending() {
            return self.project.reply(request, source, config, seq);
        }
        if self.telegram.pending() {
            return self.telegram.answer(source, config, request, seq);
        }
        if self.control.pending() {
            return self.control.reply(request, source, seq);
        }
        if self.history.pending() {
            return self.history.reply(request, source, seq);
        }
        if self.dashboard.pending() {
            return self.dashboard.reply(request, source, seq);
        }
        if self.memory.pending() {
            return self.memory.reply(request, source, seq);
        }
        if self.hooks.pending() {
            return self.hooks.reply(request, source, config, seq);
        }
        if self.harness.pending() {
            return self.harness.reply(request, source, config, seq);
        }
        if self.workflows.pending() {
            return self.workflows.reply(request, source, config, seq);
        }
        if self.wizard.pending() {
            return self.wizard.reply(request, source, config, seq);
        }
        let pending = self.pending.as_ref().ok_or("No dialog is pending")?;
        if request["op"] != "reply" || request["id"].as_u64() != Some(pending.id) {
            return Err("Unexpected dialog response".into());
        }
        let value = request.get("value").ok_or("Missing dialog response")?;
        if !value.is_null() {
            let text = value.as_str().ok_or("Invalid dialog response")?;
            let valid = match pending.mode {
                "choose" => pending.choices.iter().any(|choice| choice == text),
                "input" => text.len() <= 64_000 && !text.chars().any(char::is_control),
                "output" => text == "close",
                "external" => text == "ready",
                _ => false,
            };
            if !valid {
                return Err("Invalid dialog response".into());
            }
        }
        let pending = self.pending.take().unwrap();
        if value.is_null() {
            if let Stage::Output(refresh) = pending.stage {
                return Ok(Outcome {
                    refresh,
                    ..Outcome::default()
                });
            }
            return Ok(Outcome {
                message: "Cancelled".into(),
                ..Outcome::default()
            });
        }
        let text = value.as_str().unwrap().trim();
        match pending.stage {
            Stage::RuntimeRoot(expected) => self.runtime_value(seq, text.into(), expected, None),
            Stage::RuntimeValue { key, expected } => {
                let value = match expected.runtime.set(&key, text) {
                    Ok(value) => value,
                    Err(error) => return self.runtime_value(seq, key, expected, Some(&error)),
                };
                let before = expected.runtime.display(&key)?;
                let after = value.display(&key)?;
                let mut updated = (*expected).clone();
                updated.runtime = value;
                self.confirm(seq, Commit::Configure { expected, updated: Box::new(updated) },
                    &format!("Save {key}: {before} → {after}. Applies to subsequent operations; existing terminals keep their current dimensions."))
            }
            Stage::InterfaceRoot(expected) => {
                self.interface_value(seq, text.into(), expected, None)
            }
            Stage::InterfaceValue { key, expected } => {
                let value = match expected.ui.set(&key, text) {
                    Ok(value) => value,
                    Err(error) => return self.interface_value(seq, key, expected, Some(&error)),
                };
                let before = expected.ui.display(&key)?;
                let after = value.display(&key)?;
                let mut updated = (*expected).clone();
                updated.ui = value;
                self.confirm(seq, Commit::Configure { expected, updated: Box::new(updated) },
                    &format!("Save {key}: {before} → {after}. Interface behavior updates after saving; startup splash and graphics detection apply on the next launch."))
            }
            Stage::HookTool(harness) => {
                if text == "herdr" {
                    return self.hooks.herdr(config, &harness, source, seq);
                }
                if text == "remove" {
                    return self.hooks.remove(&harness, source, seq);
                }
                if text == "details" {
                    let rows = &self.view.as_ref().unwrap().health["hooks"]["tools"];
                    let row = rows
                        .as_array()
                        .and_then(|rows| rows.iter().find(|r| r["tool"] == harness))
                        .ok_or("Hook observation changed")?;
                    let detail = super::dialog_text::format(row)
                        .map_err(|_| "Cannot format hook details")?;
                    return self.output(seq, "Hook details", &detail, false);
                }
                let mut view = self.view.as_ref().unwrap().clone();
                if let Some(panes) = view.snapshot["panes"].as_array_mut() {
                    panes.retain(|p| p["agent"] == harness);
                }
                view.selected = None;
                self.hooks.start(view, source, config, seq)
            }
            Stage::HookSwitch(expected, option) => {
                if text == "cancel" {
                    return Ok(Outcome::default());
                }
                let Answer::Text(message) =
                    source.session(config, Request::HookSwitch { expected, option })?
                else {
                    return Err("Invalid hook switch outcome".into());
                };
                Ok(Outcome {
                    message,
                    refresh: true,
                    ..Default::default()
                })
            }
            Stage::GoalSelect(goals) => {
                let row = goals
                    .get(
                        text.parse::<usize>()
                            .map_err(|_| "Invalid goal selection")?,
                    )
                    .ok_or("Goal selection changed")?
                    .clone();
                let detail = super::dialog_text::format(&row).map_err(|_| "Cannot format goal")?;
                self.choose(
                    seq,
                    Stage::GoalRelease(row),
                    "Confirm goal release",
                    vec![
                        json!(["cancel", "Cancel", "Keep the goal unchanged"]),
                        json!([
                            "yes",
                            "Release",
                            "Complete only the exact reviewed goal version"
                        ]),
                    ],
                    &detail,
                )
            }
            Stage::GoalRelease(row) => {
                if text == "cancel" {
                    return Ok(Outcome::default());
                }
                let id = row["id"]
                    .as_str()
                    .ok_or("Missing goal identity")?
                    .to_owned();
                let scope = serde_json::from_value(row["scope"].clone())
                    .map_err(|_| "Invalid goal scope")?;
                let epoch = row["epoch"].as_i64().ok_or("Invalid goal revision")?;
                let Answer::Text(message) =
                    source.session(config, Request::ReleaseGoal { id, scope, epoch })?
                else {
                    return Err("Invalid goal outcome".into());
                };
                Ok(Outcome {
                    message,
                    refresh: true,
                    ..Default::default()
                })
            }
            Stage::ProjectBackend => {
                let backend = match text {
                    "native" => crate::core::identity::Backend::Native,
                    "tmux" => crate::core::identity::Backend::Tmux,
                    "herdr" => crate::core::identity::Backend::Herdr,
                    _ => return Err("Unknown terminal backend".into()),
                };
                if backend == crate::core::identity::Backend::Native {
                    return self.input(
                        seq,
                        Stage::ProjectName {
                            backend,
                            anchor: None,
                        },
                        "Project name",
                    );
                }
                let mut seen = std::collections::HashSet::new();
                let panes = self
                    .panes()
                    .into_iter()
                    .filter(|p| {
                        crate::adapters::terminals::identity(p)
                            .is_ok_and(|id| id.backend == backend && seen.insert(id.endpoint))
                    })
                    .collect::<Vec<_>>();
                if panes.is_empty() {
                    if backend == crate::core::identity::Backend::Herdr {
                        return Err("No live Herdr server found. Use Setup → Dependencies to install Herdr, then open a Herdr session. The built-in native terminal works immediately.".into());
                    }
                    self.input(
                        seq,
                        Stage::ProjectName {
                            backend,
                            anchor: None,
                        },
                        "Project name",
                    )
                } else {
                    let options = Self::picker_options(&panes);
                    self.choose(
                        seq,
                        Stage::ProjectServer { backend, panes },
                        "Choose the project server",
                        options,
                        "",
                    )
                }
            }
            Stage::ProjectServer { backend, panes } => self.input(
                seq,
                Stage::ProjectName {
                    backend,
                    anchor: Some(pick(&panes, text)?),
                },
                "Project name",
            ),
            Stage::ProjectName { backend, anchor } => {
                if text.is_empty()
                    || text.len() > 80
                    || !text
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                {
                    return Err("Use letters, digits, hyphens and underscores".into());
                }
                self.input(
                    seq,
                    Stage::ProjectPath {
                        backend,
                        anchor,
                        name: text.into(),
                    },
                    "Project directory (Enter for the configured workspace)",
                )
            }
            Stage::ProjectPath {
                backend,
                anchor,
                name,
            } => {
                let workspace = std::path::Path::new(&config.agent_home);
                let path = if let Ok(rest) = std::path::Path::new(text).strip_prefix("~") {
                    let home = std::env::var_os("HOME")
                        .or_else(|| std::env::var_os("USERPROFILE"))
                        .ok_or("Home directory unavailable")?;
                    std::path::PathBuf::from(home).join(rest)
                } else {
                    workspace.join(text)
                };
                if crate::core::layouts::check_path(&path).is_err() || !path.is_dir() {
                    return self.dialog(seq, Stage::ProjectPath { backend, anchor, name }, "input",
                        "Choose an existing project directory",
                        json!({"description":format!("Enter a directory or leave blank for {}. Parent traversal and linked paths are unavailable.",workspace.display())}));
                }
                self.workspace_tool(
                    seq,
                    WorkspaceRequest::Create {
                        backend,
                        anchor,
                        name,
                        cwd: path
                            .to_str()
                            .ok_or("Project directory must be UTF-8")?
                            .into(),
                        tool: String::new(),
                    },
                )
            }
            Stage::Organize(pane) => {
                if text.starts_with("rename") || text == "new-group" {
                    self.input(
                        seq,
                        Stage::OrganizeLabel {
                            pane,
                            operation: text.into(),
                        },
                        "Label",
                    )
                } else {
                    let request = WorkspaceRequest::Organize {
                        pane,
                        operation: text.into(),
                        label: String::new(),
                        tool: "shell".into(),
                    };
                    if text == "split" {
                        self.workspace_tool(seq, request)
                    } else {
                        self.workspace_confirm(seq, request)
                    }
                }
            }
            Stage::OrganizeLabel { pane, operation } => {
                if text.is_empty() || text.chars().count() > 80 {
                    return Err("Use a printable label of 1 to 80 characters".into());
                }
                let needs_tool = operation == "new-group";
                let request = WorkspaceRequest::Organize {
                    pane,
                    operation,
                    label: text.into(),
                    tool: "shell".into(),
                };
                if needs_tool {
                    self.workspace_tool(seq, request)
                } else {
                    self.workspace_confirm(seq, request)
                }
            }
            Stage::NewDestination(panes) => {
                let (placement, index) = parse_placement(text);
                let pane = pick(&panes, index)?;
                let operation = if placement == Placement::Right {
                    "split-right"
                } else {
                    "split-below"
                };
                self.spawn_anchor = Some(pane.clone());
                self.workspace_tool(
                    seq,
                    WorkspaceRequest::Organize {
                        pane,
                        operation: operation.into(),
                        label: String::new(),
                        tool: "shell".into(),
                    },
                )
            }
            Stage::WorkspaceTool(mut request) => {
                let selected = self.select_tool(text)?;
                let text = selected.as_str();
                if text == "claude" && self.catalog.claude_full {
                    request.set_tool("claude@full");
                    let description = request.description();
                    return self.review_agent(seq, Commit::Workspace(request), description, text);
                }
                if matches!(text, "codex" | "claude") {
                    let options = super::permissions::choices(text)
                        .iter()
                        .filter(|choice| choice.0 != "auto" || self.profile.preset.is_none())
                        .map(|c| json!([c.0, c.1, c.2]))
                        .collect::<Vec<_>>();
                    return self.choose(seq,Stage::WorkspacePermission(request,text.into()),"Permissions for this new thread",options,
                        "This choice affects only the new agent. Existing panes keep their policy. Full access permits unrestricted commands and edits. Your native account, sign-in and administrator policy remain authoritative.");
                }
                request.set_tool(text);
                self.workspace_confirm(seq, *request)
            }
            Stage::WorkspacePermission(mut request, tool) => {
                let selection = if text == "native" {
                    tool
                } else {
                    format!("{tool}@{text}")
                };
                super::permissions::parse(&selection)?;
                request.set_tool(&selection);
                let description = request.description();
                self.review_agent(
                    seq,
                    Commit::Workspace(request),
                    description,
                    super::permissions::parse(&selection)?.0,
                )
            }
            Stage::Identity(commit, mut description) => {
                if let Some(key) = text.strip_prefix("pin:") {
                    let pin = self
                        .catalog
                        .pins
                        .get(key)
                        .ok_or("Missing identity")?
                        .clone();
                    description.push_str(&format!("\nIdentity: {}", pin.display_name));
                    self.profile.identity = Some((key.into(), pin));
                } else {
                    description.push_str("\nIdentity: harness default");
                }
                self.confirm(seq, *commit, &description)
            }

            Stage::Native(pane) => {
                let mut frames = vec![json!({"version":2,"kind":"external_done"})];
                let message = match source.session(config, Request::Native(pane)) {
                    Ok(Answer::Text(message)) => message,
                    Ok(_) => "Native client returned an unexpected result".into(),
                    Err(message) => {
                        frames.push(json!({"version":2,"kind":"error","message":message}));
                        message
                    }
                };
                Ok(Outcome {
                    frames,
                    refresh: true,
                    message,
                    ..Outcome::default()
                })
            }

            Stage::Output(refresh) => Ok(Outcome {
                refresh,
                ..Outcome::default()
            }),
            Stage::Pick { action, panes } => {
                let pane = pick(&panes, text)?;
                self.for_pane(&action, pane, source, config, seq)
            }
            Stage::Terminal(pane) => {
                let mut view = self.view.take().ok_or("Missing terminal menu view")?;
                view.selected = Some(pane);
                self.start(text, view, source, config, seq)
            }
            Stage::LinkedViews(panes) => self.confirm(
                seq,
                Commit::Terminal {
                    pane: pick(&panes, text)?,
                    action: Action::Focus,
                },
                "Focus selected linked view",
            ),
            Stage::ChooseCheckpoint(keys) => {
                if !keys.iter().any(|key| key == text) {
                    return Err("Checkpoint selection changed".into());
                }
                self.checkpoint_menu(text, source, config, seq)
            }
            Stage::SaveName { pane, open_after } => {
                if text.is_empty() || text.chars().count() > 100 {
                    return Err("Use a checkpoint name between 1 and 100 characters".into());
                }
                self.choose(
                    seq,
                    Stage::SaveKind {
                        pane,
                        name: text.into(),
                        open_after,
                    },
                    "What should be saved?",
                    vec![
                        json!([
                            "reference",
                            "Session reference only",
                            "Save the reported native ID and project directory."
                        ]),
                        json!([
                            "context",
                            "Visible output + session reference if available",
                            "Save the last 120 lines privately, even without a native session ID; context-only saves support handoff, not native resume or fork."
                        ]),
                    ],
                    "",
                )
            }
            Stage::SaveKind {
                pane,
                name,
                open_after,
            } => {
                let label = format!("Save private checkpoint for {}", description(&pane));
                self.confirm(
                    seq,
                    Commit::Save {
                        pane,
                        open_after,
                        request: SaveRequest {
                            name,
                            sid: String::new(),
                            include_output: text == "context",
                        },
                    },
                    &label,
                )
            }
            Stage::Checkpoint(row) => match text {
                "details" => self.output(
                    seq,
                    "Saved checkpoint",
                    &super::dialog_text::format(&row).map_err(|_| "Cannot format checkpoint")?,
                    false,
                ),
                "remove" => self.confirm(
                    seq,
                    Commit::Remove(row.key),
                    &format!(
                        "Remove saved reference “{}”; native history and terminals are unaffected",
                        row.checkpoint.name
                    ),
                ),
                "handoff" => self.targets(source, config, seq, row.checkpoint, Some(row.key), None),
                _ => self.fork_license(
                    (
                        row.checkpoint,
                        Some(row.key),
                        if text == "fork" {
                            Operation::NativeFork
                        } else {
                            Operation::Resume
                        },
                        None,
                    ),
                    source,
                    config,
                    seq,
                ),
            },
            Stage::Fork { pane, checkpoint } => match text {
                "quick" => self.quick_launch(checkpoint, pane, source, config, seq),
                "retry" => self.for_pane("terminal.fork", pane, source, config, seq),
                "handoff" => self.targets(source, config, seq, checkpoint, None, Some(pane)),
                _ => self.fork_license(
                    (checkpoint, None, Operation::NativeFork, Some(pane)),
                    source,
                    config,
                    seq,
                ),
            },
            Stage::License {
                checkpoint,
                key,
                source: source_pane,
                choices,
            } => {
                let license = if text == "current" {
                    None
                } else {
                    Some(
                        text.parse::<usize>()
                            .ok()
                            .and_then(|index| choices.get(index))
                            .cloned()
                            .ok_or("Fork license is no longer available")?,
                    )
                };
                let target = checkpoint.harness.clone();
                self.destinations(
                    (checkpoint, key, Operation::NativeFork, source_pane),
                    &target,
                    source,
                    config,
                    seq,
                    license,
                )
            }
            Stage::Target {
                checkpoint,
                key,
                source: source_pane,
            } => {
                let selected = self.select_tool(text)?;
                self.destinations(
                    (checkpoint, key, Operation::Handoff, source_pane),
                    &selected,
                    source,
                    config,
                    seq,
                    None,
                )
            }
            Stage::Destination {
                checkpoint,
                key,
                operation,
                target,
                source: source_pane,
                panes,
                license,
            } => {
                let (placement, index) = parse_placement(text);
                let parent = pick(&panes, index)?;
                self.review_launch(
                    seq,
                    Launch {
                        checkpoint,
                        key,
                        operation,
                        target,
                        parent,
                        source: source_pane,
                        placement,
                        license,
                    },
                )
            }
            Stage::Confirm(commit) => {
                if text == "cancel" {
                    return Ok(Outcome {
                        message: "Cancelled".into(),
                        ..Outcome::default()
                    });
                }
                self.commit(*commit, source, config, seq)
            }
            Stage::Text { pane, rename } => {
                if text.is_empty() {
                    return Err("Supply nonempty text".into());
                }
                let label = format!(
                    "{} {}",
                    if rename { "Rename" } else { "Send input to" },
                    description(&pane)
                );
                self.confirm(
                    seq,
                    Commit::Terminal {
                        pane,
                        action: if rename {
                            Action::Rename(text.into())
                        } else {
                            Action::Send(text.into())
                        },
                    },
                    &label,
                )
            }
            Stage::Duplicate(pane) => match text {
                "pin" => self.for_pane("terminal.pin", pane, source, config, seq),
                "unlink" => self.confirm(
                    seq,
                    Commit::Unlink(pane),
                    "Remove this session's window link; the shared window keeps running",
                ),
                "link" => {
                    let panes = self.link_destinations(&pane);
                    if panes.is_empty() {
                        return Err("No other tmux session is available for this window".into());
                    }
                    let options = Self::picker_options(&panes);
                    self.choose(
                        seq,
                        Stage::LinkDestination {
                            source: pane,
                            panes,
                        },
                        "Link the window into which session?",
                        options,
                        "",
                    )
                }
                _ => {
                    let original = crate::adapters::terminals::identity(&pane)?;
                    let panes: Vec<_> = self
                        .panes()
                        .into_iter()
                        .filter(|p| {
                            crate::adapters::terminals::identity(p).is_ok_and(|id| id != original)
                        })
                        .collect();
                    if panes.is_empty() {
                        return Err("Open another terminal first to host the viewer.".into());
                    }
                    let (options, locations) =
                        placement_options(&panes, false, LocationUse::Viewer)?;
                    self.dialog(
                        seq,
                        Stage::ViewerDestination {
                            source: pane,
                            panes,
                        },
                        "choose",
                        "Choose viewer location",
                        json!({"options":options,"locations":locations}),
                    )
                }
            },
            Stage::ViewerDestination {
                source: original,
                panes,
            } => {
                let destination = pick(&panes, text)?;
                if original["backend"] == "tmux" {
                    self.choose(
                        seq,
                        Stage::ViewerAccess {
                            source: original,
                            destination,
                        },
                        "Viewer access",
                        vec![
                            json!(["watch", "Watch only", "A read-only tmux client."]),
                            json!([
                                "type",
                                "Can type",
                                "Shared tmux input, like any attached client."
                            ]),
                        ],
                        "",
                    )
                } else {
                    self.confirm(seq,Commit::Duplicate{source:original,destination,read_only:false},"Open a Herdr native viewer. This holds its input attach slot; closing the viewer leaves the source running.")
                }
            }
            Stage::ViewerAccess {
                source: original,
                destination,
            } => self.confirm(
                seq,
                Commit::Duplicate {
                    source: original,
                    destination,
                    read_only: text == "watch",
                },
                "Open the viewer in a new pane; closing it closes only the view",
            ),
            Stage::LinkDestination {
                source: original,
                panes,
            } => self.confirm(
                seq,
                Commit::Link {
                    source: original,
                    destination: pick(&panes, text)?,
                },
                "Link this window into the selected tmux session. Nothing is moved or restarted.",
            ),
            Stage::PickLayout(names) => {
                if !names.iter().any(|name| name == text) {
                    return Err("Saved layout choice changed".into());
                }
                self.layout_menu(text, seq)
            }
            Stage::LayoutName => {
                let mut layouts = self.view.as_ref().unwrap().layouts.clone();
                layouts.save_layout(text, layouts.current.clone())?;
                source.save_layouts(&layouts)?;
                Ok(Outcome {
                    layouts: Some(layouts),
                    message: format!("Layout “{text}” saved privately"),
                    ..Outcome::default()
                })
            }
            Stage::Layout(name) => {
                if text == "delete" {
                    self.confirm(
                        seq,
                        Commit::DeleteLayout(name.clone()),
                        &format!("Delete layout “{name}”"),
                    )
                } else {
                    let mut layouts = self.view.as_ref().unwrap().layouts.clone();
                    layouts.open_layout(&name)?;
                    source.save_layouts(&layouts)?;
                    Ok(Outcome {
                        layouts: Some(layouts),
                        restore: true,
                        message: format!("Opened “{name}”; missing terminals are never rebound"),
                        ..Outcome::default()
                    })
                }
            }
        }
    }
    fn commit<S: Source>(
        &mut self,
        commit: Commit,
        source: &mut S,
        config: &ControlConfig,
        seq: &mut u64,
    ) -> Result<Outcome> {
        let open_saved = matches!(
            &commit,
            Commit::Save {
                open_after: true,
                ..
            }
        );
        let opens_terminal = match &commit {
            Commit::Launch(_) => true,
            Commit::Workspace(request) => match &**request {
                WorkspaceRequest::Create { .. } => true,
                WorkspaceRequest::Organize { operation, .. } => {
                    operation == "new-group"
                        || operation == "split"
                        || operation.starts_with("split-")
                }
            },
            _ => false,
        };
        let request = match commit {
            Commit::Workspace(request) if self.profile.active() => {
                Request::ProfiledWorkspace(request, Box::new(std::mem::take(&mut self.profile)))
            }
            Commit::Workspace(request) => Request::Workspace(request),
            Commit::Native(pane) => {
                return self.dialog(
                    seq,
                    Stage::Native(pane),
                    "external",
                    "Open native tool",
                    json!({"description":"F11 or Ctrl+] then D returns to Daedalus. Only the viewer closes; the source terminal and its agent keep running."}),
                );
            }
            Commit::Configure { expected, updated } => Request::Configure { expected, updated },
            Commit::Save { pane, request, .. } => Request::Save { pane, request },
            Commit::Remove(key) => Request::Remove(key),
            Commit::Launch(launch) => Request::Launch {
                profile: Box::new(std::mem::take(&mut self.profile)),
                checkpoint: Box::new(launch.checkpoint),
                key: launch.key,
                operation: launch.operation,
                target: launch.target,
                parent: launch.parent,
                source: launch.source,
                placement: launch.placement,
                license: launch.license,
            },
            Commit::Terminal { pane, action } => Request::Terminal { pane, action },
            Commit::Duplicate {
                source,
                destination,
                read_only,
            } => Request::Duplicate {
                source,
                destination,
                read_only,
            },
            Commit::Link {
                source,
                destination,
            } => Request::Link {
                source,
                destination,
            },
            Commit::Unlink(pane) => Request::Unlink(pane),
            Commit::DeleteLayout(name) => {
                let mut layouts = self.view.as_ref().unwrap().layouts.clone();
                layouts
                    .layouts
                    .remove(&name)
                    .ok_or("Layout already removed")?;
                source.save_layouts(&layouts)?;
                return Ok(Outcome {
                    layouts: Some(layouts),
                    message: "Layout deleted".into(),
                    ..Outcome::default()
                });
            }
        };
        match source.session(config, request)? {
            Answer::Configured {
                configuration,
                message,
            } => Ok(Outcome {
                configuration: Some(*configuration),
                message,
                refresh: true,
                ..Outcome::default()
            }),
            Answer::Saved(row) if open_saved => {
                let name = row.checkpoint.name.clone();
                let mut outcome = self.checkpoint_options(row, seq)?;
                outcome.refresh = true;
                outcome.message =
                    format!("Checkpoint saved: {name}. Choose how to open it in a new pane.");
                Ok(outcome)
            }
            Answer::Saved(row) => self.output(
                seq,
                "Checkpoint saved",
                &format!(
                    "{}\nSession ID: {}\nStored in {}",
                    row.checkpoint.name,
                    if row.checkpoint.sid.is_empty() {
                        "Not reported; context-only checkpoint"
                    } else {
                        &row.checkpoint.sid
                    },
                    row.registry
                ),
                true,
            ),
            Answer::Receipt(receipt)
                if opens_terminal
                    && receipt.state
                        != crate::adapters::terminal_actions::ReceiptState::Unconfirmed
                    && receipt.terminal.is_some() =>
            {
                Ok(Outcome {
                    open_terminal: receipt.terminal,
                    refresh: true,
                    message: receipt.message,
                    ..Outcome::default()
                })
            }
            Answer::Receipt(receipt) => self.output(seq, "Result", &receipt.message, true),
            Answer::Text(text) => self.output(seq, "Result", &text, true),
            _ => Err("Unexpected session operation response".into()),
        }
    }
}
fn pick(panes: &[Value], value: &str) -> Result<Value> {
    value
        .parse::<usize>()
        .ok()
        .and_then(|index| panes.get(index))
        .cloned()
        .ok_or_else(|| "Terminal choice is no longer available".into())
}

#[cfg(test)]
mod tests {
    use super::super::backend::Observations;
    use super::*;
    use std::path::Path;

    #[derive(Default)]
    struct Mock {
        catalog: crate::app::launch_profiles::Catalog,
        shell_receipt: Option<Receipt>,
        save_reply: Option<CheckpointRow>,
        launch_receipt: Option<Receipt>,
        configuration_directory: Option<std::path::PathBuf>,
        requests: Vec<Request>,
        layouts: Vec<Layouts>,
        fail_effect: bool,
        supported: bool,
        missing_sid: bool,
        codex: bool,
        licenses: Vec<super::super::fork_licenses::Choice>,
    }
    fn checkpoint() -> Checkpoint {
        serde_json::from_value(
            json!({"name":"saved","harness":"claude","sid":"abc-123","cwd":crate::test_support::path("/tmp/project")}),
        )
        .unwrap()
    }
    fn row() -> CheckpointRow {
        CheckpointRow {
            key: "checkpoint:stable".into(),
            checkpoint: checkpoint(),
            registry: "dashboard-checkpoints.json".into(),
        }
    }
    impl Source for Mock {
        fn launch_catalog(&self) -> Result<crate::app::launch_profiles::Catalog> {
            Ok(self.catalog.clone())
        }
        fn configuration_file(&mut self, expected: &ControlConfig) -> Result<std::path::PathBuf> {
            let path = self
                .configuration_directory
                .as_ref()
                .ok_or("No fixture configuration")?
                .join("control.json");
            let bytes = std::fs::read(&path).map_err(|_| "Cannot read fixture")?;
            if &ControlConfig::parse(&bytes)? != expected {
                return Err("Configuration changed".into());
            }
            Ok(path)
        }
        fn prepare_configuration(
            &mut self,
            expected: &ControlConfig,
            updated: ControlConfig,
        ) -> Result<super::super::setup::SetupPlan> {
            super::super::setup::SetupPlan::edit_if_current(
                self.configuration_directory
                    .as_deref()
                    .ok_or("No fixture configuration")?,
                expected,
                updated,
            )
        }
        fn apply_configuration(
            &mut self,
            plan: super::super::setup::SetupPlan,
        ) -> Result<ControlConfig> {
            let directory = self
                .configuration_directory
                .as_ref()
                .ok_or("No fixture configuration")?;
            if plan.preview.destination != directory.join("control.json") {
                return Err("Configuration directory changed".into());
            }
            let expected = ControlConfig::parse(
                &std::fs::read(directory.join("control.json"))
                    .map_err(|_| "Cannot read fixture")?,
            )?;
            let updated = plan.config().clone();
            plan.apply()?;
            self.requests.push(Request::Configure {
                expected: Box::new(expected),
                updated: Box::new(updated.clone()),
            });
            Ok(updated)
        }
        fn refresh(&mut self, _: &ControlConfig) -> Result<Observations> {
            Ok(Observations::default())
        }
        fn preview(&mut self, _: &Value, _: usize) -> Result<String> {
            Ok("isolated preview".into())
        }
        fn save_layouts(&mut self, layouts: &Layouts) -> Result<()> {
            self.layouts.push(layouts.clone());
            Ok(())
        }
        fn session(&mut self, _: &ControlConfig, request: Request) -> Result<Answer> {
            let answer = match &request {
                Request::Workspace(_) if self.shell_receipt.is_some() => {
                    Answer::Receipt(self.shell_receipt.take().unwrap())
                }
                Request::Configure { updated, .. } => Answer::Configured {
                    configuration: updated.clone(),
                    message: "Configured".into(),
                },
                Request::Save { .. } if self.save_reply.is_some() => {
                    Answer::Saved(self.save_reply.take().unwrap())
                }
                Request::Launch { .. } if self.launch_receipt.is_some() => {
                    Answer::Receipt(self.launch_receipt.take().unwrap())
                }
                Request::Load(_) => {
                    let mut row = row();
                    if self.codex {
                        row.checkpoint.harness = "codex".into();
                    }
                    Answer::Saved(row)
                }
                Request::Licenses(_) => Answer::Licenses(self.licenses.clone()),
                Request::HandoffTargets => Answer::HandoffTargets(vec!["codex", "claude", "pi"]),
                Request::Live(pane) => {
                    let mut frozen = pane.clone();
                    frozen["_daedalus_handoff_process"] = json!({"pid":123,"start":"456","argv_hash":"fixture","cwd":crate::test_support::path("/tmp/project"),"profile":""});
                    let mut row = checkpoint();
                    if self.codex {
                        row.harness = "codex".into();
                    }
                    if self.missing_sid {
                        row.sid.clear();
                    }
                    Answer::Live {
                        checkpoint: row,
                        source: frozen,
                    }
                }
                Request::Capabilities(harness) => Answer::Capabilities(Capabilities {
                    harness: harness.clone(),
                    binary: "/mock/tool".into(),
                    resume: self.supported,
                    native_fork: self.supported,
                    handoff: self.supported,
                }),
                Request::Attach { mode, node, .. } => Answer::Frame(
                    json!({"mode":if *mode==AttachMode::Observe {"observe"}else{"control"},"node":node,"argv":["mock","attach"]}),
                ),
                _ => Answer::Text("Submitted; completion is not confirmed".into()),
            };
            let effect = matches!(
                &request,
                Request::Save { .. }
                    | Request::Native(_)
                    | Request::Launch { .. }
                    | Request::Remove(_)
                    | Request::Terminal { .. }
                    | Request::Duplicate { .. }
                    | Request::Link { .. }
                    | Request::Unlink(_)
            );
            self.requests.push(request);
            if effect && self.fail_effect {
                Err("Terminal generation changed".into())
            } else {
                Ok(answer)
            }
        }
    }
    fn pane() -> Value {
        json!({"backend":"tmux","server":"tmux@/tmp/mock.sock","socket":crate::test_support::path("/tmp/mock.sock"),"pane_id":"%1","terminal_id":"generation-original","session":"project","session_id":"$1","window_id":"@1"})
    }
    fn view() -> View {
        View {
            snapshot: json!({"panes":[pane()]}),
            health: json!({}),
            layouts: Layouts::default(),
            selected: Some(pane()),
            checkpoint: None,
            node: "synthetic-node".into(),
        }
    }
    fn config() -> ControlConfig {
        ControlConfig::fresh(Path::new(crate::test_support::path("/tmp/project"))).unwrap()
    }
    fn reply(
        menu: &mut SessionMenu,
        source: &mut Mock,
        sequence: &mut u64,
        value: Value,
    ) -> Result<Outcome> {
        menu.reply(
            &json!({"op":"reply","id":*sequence,"value":value}),
            source,
            &config(),
            sequence,
        )
    }
    fn start(
        menu: &mut SessionMenu,
        source: &mut Mock,
        sequence: &mut u64,
        action: &str,
    ) -> Outcome {
        menu.start(action, view(), source, &config(), sequence)
            .unwrap()
    }

    #[test]
    fn quick_fork_skips_destination_and_license_but_only_launches_below_clicked_generation_after_confirmation()
     {
        for codex in [true, false] {
            let mut source = Mock {
                supported: true,
                codex,
                ..Mock::default()
            };
            source.catalog.claude_full = true;
            let (mut menu, mut seq) = (SessionMenu::default(), 0);
            let mut v = view();
            let mut clicked = pane();
            clicked["pane_id"] = json!("%9");
            clicked["terminal_id"] = json!("second-generation");
            v.snapshot["panes"] = json!([pane(), clicked]);
            v.selected = Some(clicked);
            let review = menu
                .start("terminal.quick-fork", v, &mut source, &config(), &mut seq)
                .unwrap();
            assert_eq!(review.frames[0]["title"], "Confirm action");
            let label = review.frames[0]["description"].as_str().unwrap();
            assert!(label.contains("below") && label.contains("%9"));
            assert_eq!(label.contains("--dangerously-skip-permissions"), !codex);
            assert!(
                !source
                    .requests
                    .iter()
                    .any(|r| matches!(r, Request::Launch { .. } | Request::Licenses(_)))
            );
            reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
            assert!(
                matches!(source.requests.last(),Some(Request::Launch{parent,source:Some(original),operation:Operation::NativeFork,placement:Placement::Split,profile,..}) if parent["terminal_id"]=="second-generation" && original["pane_id"]=="%9" && profile.claude_full!=codex)
            );
            assert!(reply(&mut menu, &mut source, &mut seq, json!("yes")).is_err());
        }
    }
    #[test]
    fn terminal_menu_and_nested_fork_preserve_the_reviewed_claude_permission_mode() {
        for path in [
            vec!["terminal.quick-fork"],
            vec!["terminal.fork", "quick"],
            vec!["terminal.fork", "fork", "0"],
        ] {
            let mut source = Mock {
                supported: true,
                ..Mock::default()
            };
            source.catalog.claude_full = true;
            let (mut menu, mut seq) = (SessionMenu::default(), 0);
            let mut result = start(&mut menu, &mut source, &mut seq, "synthetic-node");
            for action in path {
                assert!(
                    result.frames[0]["options"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|o| o[0] == action),
                    "{action}"
                );
                result = reply(&mut menu, &mut source, &mut seq, json!(action)).unwrap();
            }
            assert_eq!(result.frames[0]["title"], "Confirm action");
            let description = result.frames[0]["description"].as_str().unwrap();
            assert!(
                description.contains("--dangerously-skip-permissions")
                    && description.contains("below")
            );
            reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
            assert!(
                matches!(source.requests.last(),Some(Request::Launch{profile,operation:Operation::NativeFork,placement:Placement::Split,..}) if profile.claude_full)
            );
        }
    }
    #[test]
    fn visual_locations_keep_fork_source_separate_and_reject_stale_or_invalid_targets() {
        let mut source = Mock {
            supported: true,
            ..Mock::default()
        };
        let (mut menu, mut seq) = (SessionMenu::default(), 0);
        let mut v = view();
        let other = json!({"backend":"herdr","session":"lab","workspace_id":"w2","tab_id":"t9","pane_id":"p5","terminal_id":"term_lab"});
        v.snapshot["panes"] = json!([other, pane()]);
        menu.start("terminal.fork", v.clone(), &mut source, &config(), &mut seq)
            .unwrap();
        let picker = reply(&mut menu, &mut source, &mut seq, json!("fork")).unwrap();
        assert_eq!(picker.frames[0]["locations"][0]["here"], true);
        assert_eq!(picker.frames[0]["locations"][1]["place"], "lab / w2 / t9");
        assert!(reply(&mut menu, &mut source, &mut seq, json!("window:1")).is_err());
        let review = reply(&mut menu, &mut source, &mut seq, json!("right:1")).unwrap();
        assert!(
            review.frames[0]["description"]
                .as_str()
                .unwrap()
                .contains("right of lab / w2 / t9 · p5")
        );
        reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        assert!(
            matches!(source.requests.last(),Some(Request::Launch{parent,source:Some(original),placement:Placement::Right,..}) if *parent==other && original["pane_id"]=="%1")
        );
        v.snapshot["panes"][1]["terminal_id"] = json!("changed");
        assert!(
            menu.start("terminal.quick-fork", v, &mut source, &config(), &mut seq)
                .is_err()
        );
    }
    #[test]
    fn local_claude_setting_applies_to_new_splits_and_handoffs_without_auto_choice() {
        for action in ["terminal.new", "terminal.handoff"] {
            let mut source = Mock {
                supported: true,
                ..Mock::default()
            };
            source.catalog.claude_full = true;
            let (mut menu, mut seq) = (SessionMenu::default(), 0);
            start(&mut menu, &mut source, &mut seq, action);
            let (first, second) = if action == "terminal.new" {
                ("right:0", "claude")
            } else {
                ("claude", "0")
            };
            reply(&mut menu, &mut source, &mut seq, json!(first)).unwrap();
            let review = reply(&mut menu, &mut source, &mut seq, json!(second)).unwrap();
            assert_eq!(review.frames[0]["title"], "Confirm action");
            assert!(
                review.frames[0]["description"]
                    .as_str()
                    .unwrap()
                    .contains("--dangerously-skip-permissions")
            );
            reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
            match source.requests.last().unwrap() {
                Request::ProfiledWorkspace(r, p) => assert!(
                    p.claude_full
                        && matches!(&**r,WorkspaceRequest::Organize{operation,tool,..} if operation=="split-right" && tool=="claude@full")
                ),
                Request::Launch {
                    profile,
                    operation: Operation::Handoff,
                    ..
                } => assert!(profile.claude_full),
                _ => panic!("Missing reviewed launch"),
            }
        }
    }
    #[test]
    fn saved_layout_picker_opens_existing_layout_without_terminal_mutations_and_empty_picker_explains_saving()
     {
        let mut menu = SessionMenu::default();
        let mut source = Mock::default();
        let mut seq = 0;
        let empty = menu
            .start("layout.open", view(), &mut source, &config(), &mut seq)
            .unwrap();
        assert!(
            empty.frames[0]["text"]
                .as_str()
                .unwrap()
                .contains("No saved layouts")
        );
        menu.cancel();
        let mut selected = view();
        selected
            .layouts
            .save_layout(
                "Desk",
                crate::core::layouts::View {
                    mode: crate::core::layouts::ViewMode::Map,
                    ..Default::default()
                },
            )
            .unwrap();
        let options = menu
            .start("layout.open", selected, &mut source, &config(), &mut seq)
            .unwrap();
        assert_eq!(options.frames[0]["options"][0][0], "Desk");
        reply(&mut menu, &mut source, &mut seq, json!("Desk")).unwrap();
        let restored = reply(&mut menu, &mut source, &mut seq, json!("open")).unwrap();
        assert!(restored.restore);
        assert_eq!(
            restored.layouts.unwrap().current.mode,
            crate::core::layouts::ViewMode::Map
        );
        assert!(source.requests.is_empty());
        assert_eq!(source.layouts.len(), 1);
    }
    #[test]
    fn save_and_open_commits_once_keeps_the_checkpoint_and_targets_the_clicked_pane() {
        for cancel_launch in [false, true] {
            let mut source = Mock {
                supported: true,
                save_reply: Some(row()),
                launch_receipt: Some(Receipt {
                    state: crate::adapters::terminal_actions::ReceiptState::Submitted,
                    message: "Launch submitted; readiness unconfirmed".into(),
                    terminal: Some(
                        json!({"backend":"tmux","socket":crate::test_support::path("/tmp/mock.sock"),"pane_id":"%9","terminal_id":"new-generation"}),
                    ),
                }),
                ..Mock::default()
            };
            let mut menu = SessionMenu::default();
            let mut seq = 0;
            let mut selected = view();
            let clicked = pane();
            let mut other = pane();
            other["pane_id"] = json!("%0");
            other["terminal_id"] = json!("other-generation");
            selected.snapshot["panes"] = json!([other, clicked]);
            menu.start(
                "checkpoint.save-open",
                selected,
                &mut source,
                &config(),
                &mut seq,
            )
            .unwrap();
            reply(&mut menu, &mut source, &mut seq, json!("Saved session")).unwrap();
            reply(&mut menu, &mut source, &mut seq, json!("context")).unwrap();
            assert!(source.requests.is_empty());
            let saved = reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
            assert!(saved.refresh && saved.message.contains("Checkpoint saved"));
            assert_eq!(source.requests.len(), 1);
            assert!(
                matches!(&source.requests[0],Request::Save {pane:actual,request} if actual==&clicked && request.name=="Saved session" && request.include_output)
            );
            let destinations = reply(&mut menu, &mut source, &mut seq, json!("fork")).unwrap();
            assert!(
                destinations.frames[0]["options"][0][1]
                    .as_str()
                    .unwrap()
                    .starts_with("Here · below")
            );
            reply(&mut menu, &mut source, &mut seq, json!("0")).unwrap();
            let confirmation = seq;
            let result = reply(
                &mut menu,
                &mut source,
                &mut seq,
                json!(if cancel_launch { "cancel" } else { "yes" }),
            )
            .unwrap();
            assert_eq!(
                source
                    .requests
                    .iter()
                    .filter(|r| matches!(r, Request::Save { .. }))
                    .count(),
                1
            );
            assert_eq!(
                source
                    .requests
                    .iter()
                    .filter(|r| matches!(r, Request::Launch { .. }))
                    .count(),
                usize::from(!cancel_launch)
            );
            if !cancel_launch {
                assert!(
                    matches!(source.requests.last().unwrap(),Request::Launch {parent,key,operation,source,..} if parent==&clicked && key.as_deref()==Some("checkpoint:stable") && *operation==Operation::NativeFork && source.is_none())
                );
                assert_eq!(result.open_terminal.unwrap()["pane_id"], "%9");
            } else {
                assert!(result.open_terminal.is_none());
            }
            assert!(
                menu.reply(
                    &json!({"op":"reply","id":confirmation,"value":"yes"}),
                    &mut source,
                    &config(),
                    &mut seq
                )
                .is_err()
            );
            assert!(
                !source
                    .requests
                    .iter()
                    .any(|r| matches!(r, Request::Remove(_)))
            );
        }
    }
    #[test]
    fn saved_picker_loads_exact_key_and_context_only_saves_offer_handoff_without_native_resume() {
        let mut source = Mock {
            supported: true,
            ..Mock::default()
        };
        let mut menu = SessionMenu::default();
        let mut seq = 0;
        let mut selected = view();
        selected.health = json!({"checkpoints":[row()]});
        menu.start(
            "checkpoint.open-here",
            selected,
            &mut source,
            &config(),
            &mut seq,
        )
        .unwrap();
        assert!(source.requests.is_empty());
        assert!(reply(&mut menu, &mut source, &mut seq, json!("checkpoint:other")).is_err());
        reply(&mut menu, &mut source, &mut seq, json!("checkpoint:stable")).unwrap();
        assert!(matches!(&source.requests[0],Request::Load(key) if key=="checkpoint:stable"));
        menu.cancel();
        assert!(menu.spawn_anchor.is_none());
        let mut context = row();
        context.checkpoint.sid.clear();
        context.checkpoint.context_file = "/fixture/private-context.txt".into();
        let choices = menu.checkpoint_options(context, &mut seq).unwrap();
        let ids = choices.frames[0]["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r[0].as_str().unwrap())
            .collect::<Vec<_>>();
        assert!(ids.contains(&"handoff"));
        assert!(!ids.contains(&"fork") && !ids.contains(&"resume"));
    }
    #[test]
    fn uncertain_launch_never_attaches_or_retries_and_conflicted_destinations_are_excluded() {
        let mut source = Mock {
            supported: true,
            launch_receipt: Some(Receipt {
                state: crate::adapters::terminal_actions::ReceiptState::Unconfirmed,
                message: "Outcome uncertain; inspect".into(),
                terminal: Some(pane()),
            }),
            ..Mock::default()
        };
        let mut menu = SessionMenu::default();
        let mut seq = 0;
        start(
            &mut menu,
            &mut source,
            &mut seq,
            "checkpoint:checkpoint:stable",
        );
        reply(&mut menu, &mut source, &mut seq, json!("fork")).unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("0")).unwrap();
        let result = reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        assert!(result.open_terminal.is_none());
        assert!(
            result.frames[0]["text"]
                .as_str()
                .unwrap()
                .contains("uncertain")
        );
        assert_eq!(
            source
                .requests
                .iter()
                .filter(|r| matches!(r, Request::Launch { .. }))
                .count(),
            1
        );
        menu.cancel();
        let mut selected = view();
        let mut conflict = pane();
        conflict["observation_conflict"] = json!(true);
        selected.snapshot["panes"] = json!([conflict]);
        menu.view = Some(selected);
        assert!(menu.panes().is_empty());
    }
    #[test]
    fn runtime_edit_validates_reviews_cancels_and_commits_once() {
        for apply in [false, true] {
            let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
            let fields = start(&mut menu, &mut source, &mut seq, "settings.runtime");
            assert_eq!(
                fields.frames[0]["options"].as_array().unwrap().len(),
                super::super::runtime_settings::SETTINGS.len()
            );
            reply(
                &mut menu,
                &mut source,
                &mut seq,
                json!("native_launch_rows"),
            )
            .unwrap();
            let invalid = reply(&mut menu, &mut source, &mut seq, json!("0")).unwrap();
            assert_eq!(invalid.frames[0]["mode"], "input");
            assert!(source.requests.is_empty());
            let review = reply(&mut menu, &mut source, &mut seq, json!("45")).unwrap();
            let id = seq;
            assert_eq!(review.frames[0]["options"][0][0], "cancel");
            assert!(
                review.frames[0]["description"]
                    .as_str()
                    .unwrap()
                    .contains("32 → 45")
            );
            let result = reply(
                &mut menu,
                &mut source,
                &mut seq,
                json!(if apply { "yes" } else { "cancel" }),
            )
            .unwrap();
            if apply {
                let mut expected = config();
                expected.runtime.native_launch_rows = 45;
                assert_eq!(result.configuration.unwrap(), expected);
                assert!(
                    matches!(&source.requests[0], Request::Configure { expected: before, updated } if **before == config() && **updated == expected)
                );
            } else {
                assert!(source.requests.is_empty());
            }
            assert!(
                menu.reply(
                    &json!({"op":"reply","id":id,"value":"yes"}),
                    &mut source,
                    &config(),
                    &mut seq
                )
                .is_err()
            );
            assert_eq!(source.requests.len(), usize::from(apply));
        }
    }
    #[test]
    fn interface_edit_validates_reviews_and_submits_exact_configuration_once() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        let fields = start(&mut menu, &mut source, &mut seq, "settings.interface");
        assert_eq!(
            fields.frames[0]["options"].as_array().unwrap().len(),
            super::super::interface_settings::SETTINGS.len()
        );
        reply(
            &mut menu,
            &mut source,
            &mut seq,
            json!("preview_interval_ms"),
        )
        .unwrap();
        let invalid = reply(&mut menu, &mut source, &mut seq, json!("0")).unwrap();
        assert_eq!(invalid.frames[0]["mode"], "input");
        assert!(menu.pending() && source.requests.is_empty());
        let review = reply(&mut menu, &mut source, &mut seq, json!("700")).unwrap();
        let confirmation = seq;
        assert_eq!(review.frames[0]["options"][0][0], "cancel");
        let description = review.frames[0]["description"].as_str().unwrap();
        assert!(description.contains("2000 → 700"));
        assert!(source.requests.is_empty());
        let outcome = reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        let mut expected = config();
        expected.ui.preview_interval_ms = 700;
        assert_eq!(outcome.configuration.unwrap(), expected);
        assert!(
            matches!(&source.requests[0], Request::Configure { expected:before, updated } if **before == config() && **updated == expected)
        );
        assert!(
            menu.reply(
                &json!({"op":"reply", "id":confirmation, "value":"yes"}),
                &mut source,
                &config(),
                &mut seq
            )
            .is_err()
        );
        assert_eq!(source.requests.len(), 1);
    }
    #[test]
    fn cancelling_interface_edit_submits_nothing() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        start(&mut menu, &mut source, &mut seq, "settings.interface");
        reply(&mut menu, &mut source, &mut seq, json!("icons")).unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("ascii")).unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("cancel")).unwrap();
        assert!(source.requests.is_empty());
    }
    #[test]
    fn herdr_duplicate_view_menu_matches_platform_support() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        let mut terminal = pane();
        terminal["backend"] = json!("herdr");
        let outcome = menu
            .for_pane(
                "terminal.duplicate",
                terminal,
                &mut source,
                &config(),
                &mut seq,
            )
            .unwrap();
        let choices = outcome.frames[0]["options"].as_array().unwrap();
        assert_eq!(choices.iter().any(|row| row[0] == "viewer"), !cfg!(windows));
        assert!(choices.iter().any(|row| row[0] == "pin"));
        assert!(source.requests.is_empty());
    }
    #[test]
    fn quick_checkpoint_saves_private_context_once_without_dialog() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        let outcome = start(&mut menu, &mut source, &mut seq, "checkpoint.quick");
        assert!(outcome.refresh && outcome.frames.is_empty() && !menu.pending());
        assert_eq!(source.requests.len(), 1);
        assert!(
            matches!(&source.requests[0], Request::Save {request,..} if request.include_output && request.sid.is_empty() && request.name.starts_with("Quick "))
        );
    }
    #[test]
    fn checkpoint_save_invalid_reply_cancel_and_confirmation_are_single_use() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        let frame = start(&mut menu, &mut source, &mut seq, "checkpoint.save");
        assert_eq!(frame.frames[0]["mode"], "input");
        reply(&mut menu, &mut source, &mut seq, json!("release")).unwrap();
        assert!(reply(&mut menu, &mut source, &mut seq, json!("invalid-choice")).is_err());
        assert!(menu.pending());
        reply(&mut menu, &mut source, &mut seq, json!("context")).unwrap();
        let confirmation = seq;
        assert!(
            menu.reply(
                &json!({"op":"reply","id":seq+1,"value":"yes"}),
                &mut source,
                &config(),
                &mut seq
            )
            .is_err()
        );
        assert!(source.requests.is_empty());
        reply(&mut menu, &mut source, &mut seq, json!("cancel")).unwrap();
        assert!(source.requests.is_empty());
        start(&mut menu, &mut source, &mut seq, "checkpoint.save");
        reply(&mut menu, &mut source, &mut seq, json!("release")).unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("context")).unwrap();
        let confirmed = seq;
        assert!(confirmed > confirmation);
        let outcome = reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        assert_eq!(outcome.frames[0]["mode"], "output");
        assert_eq!(source.requests.len(), 1);
        match &source.requests[0] {
            Request::Save {
                pane: saved,
                request,
            } => {
                assert_eq!(saved, &pane());
                assert!(request.include_output);
                assert_eq!(request.name, "release");
            }
            _ => panic!("wrong effect"),
        }
        assert!(
            menu.reply(
                &json!({"op":"reply","id":confirmed,"value":"yes"}),
                &mut source,
                &config(),
                &mut seq
            )
            .is_err()
        );
        assert_eq!(source.requests.len(), 1);
        assert!(
            reply(&mut menu, &mut source, &mut seq, Value::Null)
                .unwrap()
                .refresh
        );
    }

    #[test]
    fn checkpoint_resume_and_fork_require_capability_then_exact_frozen_destination() {
        for choice in ["resume", "fork"] {
            let (mut menu, mut source, mut seq) = (
                SessionMenu::default(),
                Mock {
                    supported: true,
                    ..Mock::default()
                },
                0,
            );
            start(
                &mut menu,
                &mut source,
                &mut seq,
                "checkpoint:checkpoint:stable",
            );
            reply(&mut menu, &mut source, &mut seq, json!(choice)).unwrap();
            reply(&mut menu, &mut source, &mut seq, json!("0")).unwrap();
            assert!(
                !source
                    .requests
                    .iter()
                    .any(|r| matches!(r, Request::Launch { .. }))
            );
            source.fail_effect = true;
            let confirmed = seq;
            assert!(
                reply(&mut menu, &mut source, &mut seq, json!("yes"))
                    .unwrap_err()
                    .contains("generation changed")
            );
            assert!(!menu.pending());
            assert!(
                menu.reply(
                    &json!({"op":"reply","id":confirmed,"value":"yes"}),
                    &mut source,
                    &config(),
                    &mut seq
                )
                .is_err()
            );
            assert_eq!(
                source
                    .requests
                    .iter()
                    .filter(|r| matches!(r, Request::Launch { .. }))
                    .count(),
                1
            );
            match source.requests.last().unwrap() {
                Request::Launch {
                    parent,
                    key,
                    operation,
                    ..
                } => {
                    assert_eq!(parent, &pane());
                    assert_eq!(key.as_deref(), Some("checkpoint:stable"));
                    assert_eq!(
                        *operation,
                        if choice == "fork" {
                            Operation::NativeFork
                        } else {
                            Operation::Resume
                        }
                    );
                }
                _ => panic!("missing launch"),
            }
        }
    }
    #[test]
    fn codex_fork_license_is_reviewed_and_kept_for_saved_and_live_sources() {
        let choice: super::super::fork_licenses::Choice = serde_json::from_value(json!({
            "name":"fixture-license","home":crate::test_support::path("/tmp/selected-profile"),
            "catalog":crate::test_support::path("/tmp/catalog.json"),"catalog_sha256":"fixture"
        }))
        .unwrap();
        for entry in ["saved", "live"] {
            let (mut menu, mut source, mut seq) = (
                SessionMenu::default(),
                Mock {
                    supported: true,
                    codex: true,
                    licenses: vec![choice.clone()],
                    ..Mock::default()
                },
                0,
            );
            let picker = if entry == "saved" {
                start(
                    &mut menu,
                    &mut source,
                    &mut seq,
                    "checkpoint:checkpoint:stable",
                );
                reply(&mut menu, &mut source, &mut seq, json!("fork")).unwrap()
            } else {
                let first = start(&mut menu, &mut source, &mut seq, "terminal.fork");
                {
                    assert!(
                        first.frames[0]["options"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|option| option[0] == "fork")
                    );
                    reply(&mut menu, &mut source, &mut seq, json!("fork")).unwrap()
                }
            };
            assert_eq!(picker.frames[0]["title"], "Fork with which license?");
            assert!(
                picker.frames[0]["options"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row[1] == "fixture-license")
            );
            assert!(reply(&mut menu, &mut source, &mut seq, json!("99")).is_err());
            assert!(menu.pending());
            reply(&mut menu, &mut source, &mut seq, json!("0")).unwrap();
            let confirmation = reply(&mut menu, &mut source, &mut seq, json!("0")).unwrap();
            assert!(
                confirmation.frames[0]["description"]
                    .as_str()
                    .unwrap()
                    .contains("fixture-license")
            );
            assert!(
                !source
                    .requests
                    .iter()
                    .any(|r| matches!(r, Request::Launch { .. }))
            );
            reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
            match source.requests.last().unwrap() {
                Request::Launch {
                    license: Some(selected),
                    checkpoint,
                    key,
                    source: original,
                    ..
                } => {
                    assert_eq!(selected, &choice);
                    assert!(checkpoint.profile.is_empty());
                    assert_eq!(key.is_some(), entry == "saved");
                    assert_eq!(original.is_some(), entry != "saved");
                }
                _ => panic!("Confirmed fork lost its selected license"),
            }
        }
    }

    #[test]
    fn unsupported_capabilities_never_offer_destination_or_execute() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        start(
            &mut menu,
            &mut source,
            &mut seq,
            "checkpoint:checkpoint:stable",
        );
        assert!(reply(&mut menu, &mut source, &mut seq, json!("fork")).is_err());
        assert!(!menu.pending());
        assert!(
            !source
                .requests
                .iter()
                .any(|r| matches!(r, Request::Launch { .. }))
        );
    }

    #[test]
    fn remove_checkpoint_cancel_preserves_reference_and_confirm_uses_exact_key() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        start(
            &mut menu,
            &mut source,
            &mut seq,
            "checkpoint:checkpoint:stable",
        );
        reply(&mut menu, &mut source, &mut seq, json!("remove")).unwrap();
        reply(&mut menu, &mut source, &mut seq, Value::Null).unwrap();
        assert!(
            !source
                .requests
                .iter()
                .any(|r| matches!(r, Request::Remove(_)))
        );
        start(
            &mut menu,
            &mut source,
            &mut seq,
            "checkpoint:checkpoint:stable",
        );
        reply(&mut menu, &mut source, &mut seq, json!("remove")).unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        assert!(
            matches!(source.requests.last(),Some(Request::Remove(key)) if key=="checkpoint:stable")
        );
    }

    #[test]
    fn full_menu_enters_the_same_project_and_orchestration_handlers_as_direct_actions() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        start(&mut menu, &mut source, &mut seq, "synthetic-node");
        let result = reply(
            &mut menu,
            &mut source,
            &mut seq,
            json!("workspace.orchestrate"),
        )
        .unwrap();
        assert_eq!(result.frames[0]["title"], "Agent orchestration");
        menu.cancel();
        start(&mut menu, &mut source, &mut seq, "synthetic-node");
        assert_eq!(
            reply(&mut menu, &mut source, &mut seq, json!("project.review"))
                .err()
                .as_deref(),
            Some("Project Git operations are unavailable for this source")
        );
        assert!(source.requests.is_empty());
    }
    #[test]
    fn attach_watch_preserve_existing_frame_and_terminal_menu_keeps_icons() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        for (action, mode) in [
            ("terminal.attach", "control"),
            ("terminal.watch", "observe"),
        ] {
            let outcome = start(&mut menu, &mut source, &mut seq, action);
            assert_eq!(outcome.frames[0]["kind"], "attach");
            assert_eq!(outcome.frames[0]["plan"]["mode"], mode);
            assert_eq!(outcome.frames[0]["plan"]["node"], "synthetic-node");
        }
        let outcome = start(&mut menu, &mut source, &mut seq, "synthetic-node");
        assert_eq!(outcome.frames[0]["options"].as_array().unwrap().len(), 23);
        assert_eq!(outcome.frames[0]["icons"].as_array().unwrap().len(), 23);
        assert!(
            outcome.frames[0]["options"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row[0] == "telegram.route"
                    && !row[2].as_str().unwrap().contains("Not available"))
        );
    }

    #[test]
    fn save_and_restore_layout_is_private_persistence_without_terminal_operations() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        start(&mut menu, &mut source, &mut seq, "layout.save");
        let saved = reply(&mut menu, &mut source, &mut seq, json!("work")).unwrap();
        let mut saved_view = view();
        saved_view.layouts = saved.layouts.unwrap();
        menu.start(
            "layout:work",
            saved_view.clone(),
            &mut source,
            &config(),
            &mut seq,
        )
        .unwrap();
        let opened = reply(&mut menu, &mut source, &mut seq, json!("open")).unwrap();
        assert!(opened.restore);
        menu.start("layout:work", saved_view, &mut source, &config(), &mut seq)
            .unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("delete")).unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("cancel")).unwrap();
        assert_eq!(source.layouts.len(), 2);
        assert!(source.requests.is_empty());
    }
    #[test]
    fn live_handoff_and_duplicate_view_remain_distinct_confirmed_operations() {
        let (mut menu, mut source, mut seq) = (
            SessionMenu::default(),
            Mock {
                supported: true,
                ..Mock::default()
            },
            0,
        );
        start(&mut menu, &mut source, &mut seq, "terminal.fork");
        for value in ["handoff", "codex", "0", "yes"] {
            let outcome = reply(&mut menu, &mut source, &mut seq, json!(value)).unwrap();
            assert!(
                !serde_json::to_string(&outcome.frames)
                    .unwrap()
                    .contains("_daedalus_handoff_process")
            );
        }
        match source.requests.last().unwrap() {
            Request::Launch {
                operation,
                target,
                source: Some(original),
                ..
            } => {
                assert_eq!(*operation, Operation::Handoff);
                assert_eq!(target.harness, "codex");
                assert_eq!(original["terminal_id"], pane()["terminal_id"]);
                assert_eq!(
                    original["_daedalus_handoff_process"]["argv_hash"],
                    "fixture"
                );
            }
            _ => panic!("Missing explicit handoff"),
        }
        reply(&mut menu, &mut source, &mut seq, json!("close")).unwrap();
        let count = source.requests.len();
        let mut viewer = view();
        let mut peer = pane();
        peer["pane_id"] = json!("%2");
        peer["terminal_id"] = json!("peer");
        viewer.snapshot["panes"] = json!([pane(), peer]);
        menu.start(
            "terminal.duplicate",
            viewer,
            &mut source,
            &config(),
            &mut seq,
        )
        .unwrap();
        for value in ["viewer", "0", "watch"] {
            reply(&mut menu, &mut source, &mut seq, json!(value)).unwrap();
        }
        assert_eq!(source.requests.len(), count);
        reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        match source.requests.last().unwrap() {
            Request::Duplicate {
                source: original,
                destination,
                read_only,
            } => {
                assert!(read_only);
                assert_eq!(original, &pane());
                assert_eq!(destination, &peer);
            }
            _ => panic!("Viewer must never launch a fork"),
        }
    }

    #[test]
    fn tmux_pin_uses_the_canonical_socket_and_preserves_terminal_generation() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        let outcome = start(&mut menu, &mut source, &mut seq, "terminal.pin");
        let layouts = outcome.layouts.unwrap();
        assert_eq!(
            layouts.current.pins[0].server,
            crate::test_support::path("/tmp/mock.sock")
        );
        assert_eq!(layouts.current.pins[0].terminal_id, "generation-original");
        assert_eq!(source.layouts.len(), 1);
        assert!(source.requests.is_empty());
    }
    #[test]
    fn unpin_selector_removes_only_one_supplemental_generation() {
        let mut first = reference(&pane()).unwrap();
        first.generation = "one".into();
        let mut second = first.clone();
        second.generation = "two".into();
        let mut view = view();
        view.layouts.current.pins = vec![first.clone(), second.clone()];
        let legacy = tree::key_id(&[
            serde_json::to_value(&first.backend).unwrap(),
            json!(first.server),
            json!(first.pane_id),
            json!(first.terminal_id),
        ]);
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        assert!(
            menu.start(
                &format!("unpin:{legacy}"),
                view.clone(),
                &mut source,
                &config(),
                &mut seq
            )
            .is_err()
        );
        assert!(source.layouts.is_empty());
        let result = menu
            .start(
                &format!("unpin:{}", first.key()),
                view,
                &mut source,
                &config(),
                &mut seq,
            )
            .unwrap();
        let pins = result.layouts.unwrap().current.pins;
        assert_eq!(pins.len(), 1);
        assert!(pins[0].same_identity(&second));
        assert_eq!(source.layouts.len(), 1);
        assert!(source.requests.is_empty());
    }
    #[test]
    fn new_agent_and_handoff_confirm_identity_and_profile_before_any_launch() {
        use crate::app::launch_profiles::*;
        for action in ["terminal.new", "terminal.handoff", "terminal.fork"] {
            let mut source = Mock {
                supported: true,
                ..Mock::default()
            };
            source.catalog.presets.push(Preset {
                name: "Fixture local".into(),
                harness: "codex".into(),
                program: "/mock/local".into(),
                sha256: String::new(),
                history: vec![],
            });
            source.catalog.pins.insert(
                "review".into(),
                Pin {
                    display_name: "Reviewer".into(),
                    path: "/mock/role".into(),
                    sha256: String::new(),
                },
            );
            let (mut menu, mut seq) = (SessionMenu::default(), 0);
            start(&mut menu, &mut source, &mut seq, action);
            if action == "terminal.new" {
                reply(&mut menu, &mut source, &mut seq, json!("0")).unwrap();
            }
            for input in match action {
                "terminal.new" => ["preset:0", "full"],
                "terminal.handoff" => ["preset:0", "0"],
                _ => ["fork", "0"],
            } {
                reply(&mut menu, &mut source, &mut seq, json!(input)).unwrap();
            }
            let review = reply(&mut menu, &mut source, &mut seq, json!("pin:review")).unwrap();
            let label = review.frames[0]["description"].as_str().unwrap();
            assert!(label.contains("Reviewer"));
            assert_eq!(label.contains("Fixture local"), action != "terminal.fork");
            assert!(
                !source
                    .requests
                    .iter()
                    .any(|r| matches!(r, Request::Launch { .. } | Request::ProfiledWorkspace(..)))
            );
            reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
            let profile = match source.requests.last().unwrap() {
                Request::Launch { profile, .. } | Request::ProfiledWorkspace(_, profile) => profile,
                _ => panic!("Missing reviewed launch"),
            };
            assert_eq!(profile.identity.as_ref().unwrap().0, "review");
            assert_eq!(profile.preset.is_some(), action != "terminal.fork");
        }
    }
    #[test]
    fn live_fork_rechecks_without_manual_ids_and_handoff_preserves_the_source() {
        for action in ["terminal.fork", "terminal.handoff"] {
            let (mut menu, mut source, mut seq) = (
                SessionMenu::default(),
                Mock {
                    supported: true,
                    missing_sid: true,
                    ..Mock::default()
                },
                0,
            );
            let first = start(&mut menu, &mut source, &mut seq, action);
            let options = first.frames[0]["options"].as_array().unwrap();
            assert!(options.iter().all(|o| o[0] != "manual"));
            if action == "terminal.fork" {
                assert!(options.iter().all(|o| o[0] != "fork"));
                source.missing_sid = false;
                reply(&mut menu, &mut source, &mut seq, json!("retry")).unwrap();
                reply(&mut menu, &mut source, &mut seq, json!("fork")).unwrap();
            } else {
                assert!(options.iter().any(|o| o[0] == "pi"));
                reply(&mut menu, &mut source, &mut seq, json!("codex")).unwrap();
            }
            reply(&mut menu, &mut source, &mut seq, json!("0")).unwrap();
            assert!(
                !source
                    .requests
                    .iter()
                    .any(|r| matches!(r, Request::Launch { .. }))
            );
            reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
            let Request::Launch {
                checkpoint,
                operation,
                source: Some(frozen),
                ..
            } = source.requests.last().unwrap()
            else {
                panic!("missing launch")
            };
            assert_eq!(frozen["_daedalus_handoff_process"]["argv_hash"], "fixture");
            assert_eq!(checkpoint.sid.is_empty(), action == "terminal.handoff");
            assert_eq!(
                *operation,
                if action == "terminal.fork" {
                    Operation::NativeFork
                } else {
                    Operation::Handoff
                }
            );
        }
    }
    #[test]
    fn new_tmux_window_is_an_explicit_confirmed_destination() {
        let (mut menu, mut source, mut seq) = (
            SessionMenu::default(),
            Mock {
                supported: true,
                ..Mock::default()
            },
            0,
        );
        start(
            &mut menu,
            &mut source,
            &mut seq,
            "checkpoint:checkpoint:stable",
        );
        let destinations = reply(&mut menu, &mut source, &mut seq, json!("fork")).unwrap();
        assert!(
            destinations.frames[0]["options"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row[0] == "window:0")
        );
        let confirmation = reply(&mut menu, &mut source, &mut seq, json!("window:0")).unwrap();
        assert!(
            confirmation.frames[0]["description"]
                .as_str()
                .unwrap()
                .contains("NEW tmux window")
        );
        reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        assert!(matches!(
            source.requests.last(),
            Some(Request::Launch {
                placement: Placement::Window,
                ..
            })
        ));
    }
    #[test]
    fn socket_configuration_is_reviewed_and_preserves_other_fields() {
        struct Temp(std::path::PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "daedalus-menu-sockets-{}-{nonce}",
            std::process::id()
        ));
        let temp = Temp(directory);
        crate::core::layouts::write_private(
            &temp.0.join("control.json"),
            &config().encode().unwrap(),
        )
        .unwrap();
        let (mut menu, mut source, mut seq) = (
            SessionMenu::default(),
            Mock {
                configuration_directory: Some(temp.0.clone()),
                ..Default::default()
            },
            0,
        );
        start(&mut menu, &mut source, &mut seq, "workspace.socket");
        let sockets = [temp.0.join("socket, b"), temp.0.join("socket a")]
            .map(|path| path.to_str().unwrap().to_owned());
        for socket in &sockets {
            reply(&mut menu, &mut source, &mut seq, json!("add")).unwrap();
            reply(&mut menu, &mut source, &mut seq, json!(socket)).unwrap();
        }
        reply(&mut menu, &mut source, &mut seq, json!("save")).unwrap();
        assert!(source.requests.is_empty());
        let outcome = reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        let updated = outcome.configuration.unwrap();
        let mut expected = config();
        expected.tmux_sockets = sockets.to_vec();
        assert_eq!(updated, expected);
        assert!(outcome.refresh);
        assert!(
            matches!(source.requests.last(),Some(Request::Configure{expected,..}) if expected.tmux_sockets.is_empty())
        );
    }
    #[test]
    fn linked_views_use_shared_identity_not_labels_and_focus_after_confirmation() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        let mut selected = view();
        let mut linked = pane();
        linked["session_id"] = json!("$2");
        linked["session"] = json!("linked-project");
        let mut impostor = linked.clone();
        impostor["terminal_id"] = json!("replacement");
        selected.snapshot["panes"] = json!([pane(), linked, impostor]);
        let choices = menu
            .start("terminal.views", selected, &mut source, &config(), &mut seq)
            .unwrap();
        assert_eq!(choices.frames[0]["options"].as_array().unwrap().len(), 2);
        reply(&mut menu, &mut source, &mut seq, json!("1")).unwrap();
        assert!(source.requests.is_empty());
        reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        assert!(
            matches!(source.requests.last(),Some(Request::Terminal{pane,action:Action::Focus}) if pane["session_id"]=="$2" && pane["terminal_id"]=="generation-original")
        );
    }
    #[test]
    fn native_client_waits_for_tty_ready_and_always_restores_renderer_after_error() {
        let (mut menu, mut source, mut seq) = (
            SessionMenu::default(),
            Mock {
                fail_effect: true,
                ..Mock::default()
            },
            0,
        );
        start(&mut menu, &mut source, &mut seq, "terminal.native");
        let external = reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        assert_eq!(external.frames[0]["mode"], "external");
        assert!(source.requests.is_empty());
        assert!(reply(&mut menu, &mut source, &mut seq, json!("yes")).is_err());
        assert!(source.requests.is_empty());
        let done = reply(&mut menu, &mut source, &mut seq, json!("ready")).unwrap();
        assert_eq!(done.frames[0]["kind"], "external_done");
        assert_eq!(done.frames[1]["kind"], "error");
        assert!(done.refresh);
        assert_eq!(source.requests.len(), 1);
        assert!(!menu.pending());
    }
    #[test]
    fn desk_workspace_plus_starts_one_home_shell_on_the_selected_server() {
        use crate::core::identity::Backend;
        for empty in [true, false] {
            let mut view = view();
            if empty {
                view.selected = None;
                view.node.clear();
                view.snapshot = json!({"panes":[]});
            } else {
                view.snapshot["panes"][0]["workspace_label"] = json!("shell-1");
            }
            let mut source = Mock {
                shell_receipt: Some(Receipt {
                    state: crate::adapters::terminal_actions::ReceiptState::Accepted,
                    terminal: Some(json!({"pane_id":"new"})),
                    message: "Created".into(),
                }),
                ..Mock::default()
            };
            let mut menu = SessionMenu::default();
            let outcome = menu
                .start("project.home-shell", view, &mut source, &config(), &mut 0)
                .unwrap();
            assert!(outcome.frames.is_empty() && outcome.refresh && !menu.pending());
            assert_eq!(outcome.open_terminal.unwrap()["pane_id"], "new");
            let [Request::Workspace(request)] = &source.requests[..] else {
                panic!("one workspace request expected")
            };
            let WorkspaceRequest::Create {
                backend,
                anchor,
                name,
                cwd,
                tool,
            } = request.as_ref()
            else {
                panic!("expected new workspace")
            };
            assert_eq!(
                *backend,
                if empty {
                    Backend::Native
                } else {
                    Backend::Tmux
                }
            );
            assert_eq!(*anchor, (!empty).then(pane));
            assert_eq!(name, if empty { "shell-1" } else { "shell-2" });
            assert_eq!(Path::new(cwd), std::env::home_dir().unwrap());
            assert_eq!(tool, "shell");
        }
    }

    #[test]
    fn desk_shell_never_falls_back_to_another_server_after_selection_disappears() {
        let mut view = view();
        view.selected = None;
        let mut source = Mock::default();
        for empty in [false, true] {
            if empty {
                view.snapshot = json!({"panes":[]});
            }
            assert!(
                SessionMenu::default()
                    .start(
                        "project.home-shell",
                        view.clone(),
                        &mut source,
                        &config(),
                        &mut 0
                    )
                    .is_err()
            );
        }
        assert!(source.requests.is_empty());
    }
    #[test]
    fn desk_tab_creation_reviews_the_exact_pane_before_launch() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        let first = start(&mut menu, &mut source, &mut seq, "terminal.new-tab");
        assert_eq!(first.frames[0]["title"], "New tab name");
        reply(&mut menu, &mut source, &mut seq, json!("Tests")).unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("shell")).unwrap();
        assert!(source.requests.is_empty());
        reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        assert!(matches!(&source.requests[..], [Request::Workspace(request)]
            if matches!(request.as_ref(), WorkspaceRequest::Organize {pane:p,operation,label,tool}
             if p==&pane() && operation=="new-group" && label=="Tests" && tool=="shell")));
    }

    #[test]
    fn project_creation_and_organization_keep_exact_targets_and_confirm_before_effect() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        start(&mut menu, &mut source, &mut seq, "project.new");
        let directory = std::env::temp_dir();
        let folder = directory.to_str().unwrap();
        for value in ["tmux", "0", "new_project", folder, "shell"] {
            reply(&mut menu, &mut source, &mut seq, json!(value)).unwrap();
        }
        assert!(source.requests.is_empty());
        reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        match source.requests.last().unwrap() {
            Request::Workspace(request) => assert!(
                matches!(&**request,WorkspaceRequest::Create{anchor:Some(p),name,cwd,tool,..} if p==&pane()&&name=="new_project"&&cwd==folder&&tool=="shell")
            ),
            _ => panic!("Missing project create"),
        }
        reply(&mut menu, &mut source, &mut seq, json!("close")).unwrap();
        let count = source.requests.len();
        start(&mut menu, &mut source, &mut seq, "terminal.organize");
        reply(&mut menu, &mut source, &mut seq, json!("rename-group")).unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("renamed tab")).unwrap();
        assert_eq!(source.requests.len(), count);
        reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        match source.requests.last().unwrap() {
            Request::Workspace(request) => assert!(
                matches!(&**request,WorkspaceRequest::Organize{pane:p,operation,label,..} if p==&pane()&&operation=="rename-group"&&label=="renamed tab")
            ),
            _ => panic!("Missing organize"),
        }
    }
    #[test]
    fn help_and_discovery_reports_need_no_live_source_effects() {
        let mut menu = SessionMenu::default();
        let mut source = Mock::default();
        let mut seq = 0;
        let output = menu
            .start("help.reference", view(), &mut source, &config(), &mut seq)
            .unwrap();
        assert!(
            output.frames[0]["text"]
                .as_str()
                .unwrap()
                .contains("daedalus")
        );
        assert!(source.requests.is_empty());
        menu.cancel();
        let output = menu
            .start(
                "activity.discovery",
                view(),
                &mut source,
                &config(),
                &mut seq,
            )
            .unwrap();
        assert!(
            output.frames[0]["text"]
                .as_str()
                .unwrap()
                .contains("No discovery warnings")
        );
        assert!(source.requests.is_empty());
    }
    #[test]
    fn every_registered_static_action_has_a_native_dispatch_path() {
        let registry = registry::builtin();
        for action in &registry.actions {
            assert!(
                action.id == "instances.saved" || available(&action.id),
                "Missing native action {}",
                action.id
            );
        }
    }
    #[test]
    fn dynamic_goal_release_is_explicit_and_confirmation_cannot_replay() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        let mut view = view();
        view.health["hooks"] = json!({"goals":[{"id":"goal","name":"goal","directive":"Fixture goal","epoch":4,"scope":{"instance":"agent","harness":"claude","terminal":{"backend":"tmux","endpoint":"/fixture.sock","pane":"%1","generation":"generation"},"conversation":"session"}}]});
        menu.start("goal:", view.clone(), &mut source, &config(), &mut seq)
            .unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("0")).unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("cancel")).unwrap();
        assert!(source.requests.is_empty());
        menu.start("goal:", view, &mut source, &config(), &mut seq)
            .unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("0")).unwrap();
        reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        assert!(matches!(
            &source.requests[0],
            Request::ReleaseGoal { epoch: 4, .. }
        ));
        assert!(reply(&mut menu, &mut source, &mut seq, json!("yes")).is_err());
        assert_eq!(source.requests.len(), 1);
    }
    #[test]
    fn native_project_starts_without_existing_terminals_and_requires_confirmation() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        let mut empty = view();
        empty.snapshot["panes"] = json!([]);
        empty.selected = None;
        let options = menu
            .start("project.new", empty, &mut source, &config(), &mut seq)
            .unwrap();
        assert_eq!(options.frames[0]["options"][0][0], "native");
        let name = reply(&mut menu, &mut source, &mut seq, json!("native")).unwrap();
        assert_eq!(name.frames[0]["title"], "Project name");
        let config = ControlConfig::fresh(&std::env::temp_dir()).unwrap();
        for value in ["my_project", "../invalid", "", "shell"] {
            let frame = menu
                .reply(
                    &json!({"op":"reply","id":seq,"value":value}),
                    &mut source,
                    &config,
                    &mut seq,
                )
                .unwrap();
            if value == "../invalid" {
                assert_eq!(
                    frame.frames[0]["title"],
                    "Choose an existing project directory"
                );
            }
            if value.is_empty() {
                assert_eq!(frame.frames[0]["title"], "Start a shell or AI tool");
            }
        }
        assert!(source.requests.is_empty());
        reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        assert!(
            matches!(source.requests.last(), Some(Request::Workspace(request)) if matches!(&**request,
                WorkspaceRequest::Create { backend: crate::core::identity::Backend::Native, anchor: None, name, tool, .. }
                if name == "my_project" && tool == "shell"
            ))
        );
    }
    #[test]
    fn new_shell_on_an_empty_machine_uses_the_configured_workspace() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        let mut empty = view();
        empty.snapshot["panes"] = json!([]);
        empty.selected = None;
        let result = menu
            .start(
                "terminal.shell-below",
                empty,
                &mut source,
                &config(),
                &mut seq,
            )
            .unwrap();
        assert_eq!(result.frames[0]["kind"], "dialog");
        reply(&mut menu, &mut source, &mut seq, json!("yes")).unwrap();
        assert!(
            matches!(source.requests.last(),Some(Request::Workspace(r)) if matches!(&**r,
            WorkspaceRequest::Create{backend:crate::core::identity::Backend::Native,cwd,tool,..}
            if cwd==&config().agent_home && tool=="shell"))
        );
    }

    #[test]
    fn native_menus_offer_supported_organization_and_watch_guidance() {
        let (mut menu, mut source, mut seq) = (SessionMenu::default(), Mock::default(), 0);
        let mut selected = view();
        let mut terminal = pane();
        terminal["backend"] = json!("native");
        selected.selected = Some(terminal.clone());
        selected.snapshot["panes"] = json!([terminal]);
        let organize = menu
            .start(
                "terminal.organize",
                selected.clone(),
                &mut source,
                &config(),
                &mut seq,
            )
            .unwrap();
        let choices = organize.frames[0]["options"].as_array().unwrap();
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0][0], "rename-project");
        menu.cancel();
        let duplicate = menu
            .start(
                "terminal.duplicate",
                selected,
                &mut source,
                &config(),
                &mut seq,
            )
            .unwrap();
        assert!(
            duplicate.frames[0]["options"]
                .as_array()
                .unwrap()
                .iter()
                .all(|option| option[0] != "viewer")
        );
        assert!(
            duplicate.frames[0]["description"]
                .as_str()
                .unwrap()
                .contains("Watch in another Daedalus window")
        );
        assert!(source.requests.is_empty());
    }
    #[test]
    fn shell_actions_keep_returned_identity_and_only_attach_confirmed_creations() {
        for (direction, state) in [
            (
                "above",
                crate::adapters::terminal_actions::ReceiptState::Accepted,
            ),
            (
                "below",
                crate::adapters::terminal_actions::ReceiptState::Accepted,
            ),
            (
                "left",
                crate::adapters::terminal_actions::ReceiptState::Unconfirmed,
            ),
        ] {
            let mut source = Mock {
                shell_receipt: Some(Receipt {
                    state: state.clone(),
                    message: "Created".into(),
                    terminal: Some(json!({"pane_id":"new","terminal_id":"new-generation"})),
                }),
                ..Mock::default()
            };
            let mut menu = SessionMenu::default();
            let mut seq = 0;
            let outcome = start(
                &mut menu,
                &mut source,
                &mut seq,
                &format!("terminal.shell-{direction}"),
            );
            assert!(outcome.refresh);
            assert_eq!(source.requests.len(), 1);
            let Request::Workspace(request) = &source.requests[0] else {
                panic!("workspace request expected")
            };
            assert!(
                matches!(request.as_ref(),WorkspaceRequest::Organize{operation,tool,..} if operation==&format!("split-{direction}") && tool=="shell")
            );
            assert_eq!(
                outcome.open_terminal.is_some(),
                state != crate::adapters::terminal_actions::ReceiptState::Unconfirmed
            );
        }
    }
}
