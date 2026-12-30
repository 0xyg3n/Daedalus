//! Fit the PTY to each visible terminal interior. Only the foreground
//! Embed can receive keyboard or pointer input.
use crate::{
    embed::{Embed, Phase, Plan},
    model::{Ui, View, WORKSPACES},
};
use daedalus_tui::{
    adapters::terminals::Terminals,
    app::backend::PREVIEW_LIMIT,
    core::identity::{Backend, TerminalId},
};
use serde_json::Value;

fn plan(node: &str, id: &TerminalId) -> Option<Plan> {
    id.validate().ok()?;
    if id.endpoint.starts_with('-')
        || id.generation.starts_with('-')
        || id.generation.len() > 80
        || !id
            .generation
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_:-".contains(&b))
    {
        return None;
    }
    // Use fixed commands. Herdr requires a direct slot to change the PTY
    // dimensions. Do not request takeover, even if the slot is busy.
    let (adapter, argv) = match id.backend {
        Backend::Herdr => (
            "herdr-session",
            vec![
                Terminals::default().herdr.to_str()?.into(),
                "--session".into(),
                id.endpoint.clone(),
                "terminal".into(),
                "session".into(),
                "observe".into(),
                id.generation.clone(),
            ],
        ),
        Backend::Native => (
            "native-session",
            vec![
                std::env::current_exe().ok()?.to_str()?.into(),
                "terminal-native".into(),
                "stream".into(),
                id.endpoint.clone(),
                id.generation.clone(),
                "--mode".into(),
                "observe".into(),
            ],
        ),
        Backend::Tmux => return None,
    };
    let mut launch = argv.clone();
    if id.backend == Backend::Herdr {
        launch[5] = "control".into();
    }
    Some(Plan {
        node: node.into(),
        adapter: adapter.into(),
        mode: "observe".into(),
        server: id.endpoint.clone(),
        terminal: id.generation.clone(),
        observe_argv: argv,
        argv: launch,
        ..Default::default()
    })
}

fn enabled(ui: &Ui) -> bool {
    ui.page == WORKSPACES
        && ui.view == View::Desk
        && ui.remote.is_none()
        && !ui.snapshot.demo
        && ui.saver.since.is_none()
}

/// Invoked only for a successful, authorized backend preview. Keep the
/// snapshot until the observer delivers a frame, or if it can't connect.
pub fn sync(ui: &mut Ui, node: &str, item: &Value) {
    let identity = serde_json::from_value::<TerminalId>(item["observer"].clone()).ok();
    let Some(id) = identity.filter(|_| {
        enabled(ui)
            && item["text"].is_string()
            && ui.preview_targets.iter().any(|key| key == node)
            && ui.terminal_node(node).is_some_and(|n| !n.conflicted)
            && ui.preview_offsets.get(node).copied().unwrap_or_default() == 0
    }) else {
        ui.observers.remove(node);
        return;
    };
    let Some(&(rows, cols)) = ui.desk_sizes.get(node) else {
        ui.observers.remove(node);
        return;
    };
    if !(2..=1000).contains(&cols)
        || !(2..=1000).contains(&rows)
        || u32::from(cols) * u32::from(rows) > 128_000
    {
        ui.observers.remove(node);
        return;
    }
    let source = ui
        .terminal_node(node)
        .and_then(|n| ui.snapshot.tree.iter().find(|t| t.id == n.parent))
        .and_then(|tab| tab.layout.as_ref())
        .and_then(|layout| layout.panes.iter().find(|p| p.id == node))
        .map_or((rows.max(50), cols.max(160)), |pane| {
            (pane.h.clamp(2, 1000), pane.w.clamp(2, 1000))
        });
    if let Some(old) = ui.observers.get_mut(node)
        && old.plan.server == id.endpoint
        && old.plan.terminal == id.generation
    {
        old.preview_source = Some(source);
        return;
    }
    ui.observers.remove(node);
    if ui.observers.len() >= PREVIEW_LIMIT {
        return;
    }
    let Ok(mut access) = daedalus_tui::app::pane_access::PreviewAccess::new(&id) else {
        return;
    };
    if !access.allowed() {
        return;
    }
    let Some(plan) = plan(node, &id) else {
        return;
    };
    if let Ok(mut observer) = Embed::start(plan, rows, cols) {
        observer.fit_initial_native_frame();
        observer.preview_access = Some(access);
        observer.preview_source = Some(source);
        ui.observers.insert(node.into(), observer);
    }
}

pub fn prune(ui: &mut Ui) {
    if !enabled(ui) {
        ui.observers.clear();
        return;
    }
    ui.observers.retain(|node, _| {
        ui.preview_targets.contains(node)
            && ui.preview_offsets.get(node).copied().unwrap_or_default() == 0
            && ui
                .snapshot
                .tree
                .iter()
                .any(|n| n.id == *node && !n.conflicted)
    });
}

pub fn pump(ui: &mut Ui) -> bool {
    let mut dirty = false;
    ui.observers.retain(|node, observer| {
        if observer
            .preview_access
            .as_mut()
            .is_some_and(|access| !access.allowed())
        {
            ui.previews.remove(node);
            ui.last_preview = None;
            dirty = true;
            return false;
        }
        if !matches!(observer.phase, Phase::Ended(_)) {
            dirty |= observer.pump();
        }
        true
    });
    dirty
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desk_size_client_has_no_input_or_takeover_path() {
        let mut id = TerminalId {
            backend: Backend::Herdr,
            endpoint: "test".into(),
            pane: "w1:p2".into(),
            generation: "term_42".into(),
        };
        let p = plan("node", &id).unwrap();
        assert_eq!(
            &p.observe_argv[1..],
            [
                "--session",
                "test",
                "terminal",
                "session",
                "observe",
                "term_42"
            ]
        );
        assert_eq!(p.mode, "observe");
        assert_eq!(p.argv[5], "control");
        assert!(!p.argv.iter().any(|a| a == "--takeover"));
        assert!(p.control_argv.is_empty() && p.takeover_argv.is_empty() && !p.takeover);
        id.generation = "--takeover".into();
        assert!(plan("node", &id).is_none());
    }
}
