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
use std::time::{Duration, Instant};

// Bound retained screen memory across *all* hidden tabs. No stream client,
// PTY slot or scrollback is kept for a hidden terminal.
const MAX_CELLS: usize = 128_000;
const FRAME_TTL: Duration = Duration::from_secs(60);
pub struct LastFrame {
    pub screen: vt100::Parser,
    access: daedalus_tui::app::pane_access::PreviewAccess,
    at: Instant,
}
impl LastFrame {
    fn cells(&self) -> usize {
        let (rows, cols) = self.screen.screen().size();
        usize::from(rows) * usize::from(cols)
    }
}

/// Check the current inventory and access policy before displaying even one
/// cached cell. The normal audited capture is still required to go live.
pub fn saved(ui: &mut Ui, node: &str, size: (u16, u16)) -> bool {
    if !ui.desk_frames.contains_key(node) {
        return false;
    }
    let valid = enabled(ui)
        && ui.snapshot.tree.iter().any(|n| {
            n.id == node
                && !n.conflicted
                && ui.desk_frames.get_mut(node).is_some_and(|frame| {
                    frame.at.elapsed() < FRAME_TTL
                        && frame.screen.screen().size() == size
                        && frame.access.matches(&n.terminal_key)
                        && frame.access.allowed()
                })
        });
    if !valid {
        ui.desk_frames.remove(node);
        ui.previews.remove(node);
    }
    valid
}

/// When all panes are already on screen there is no need to start a new
/// controller for every workspace crossed while cycling through the list.
pub fn settling(ui: &Ui) -> bool {
    ui.view == View::Desk
        && ui.desk_switched.is_some_and(|at| {
            at.elapsed() < Duration::from_millis(ui.settings.preview_settle_ms.min(120))
        })
        && ui.preview_targets.iter().all(|node| {
            ui.desk_frames.contains_key(node)
                && ui.preview_offsets.get(node).copied().unwrap_or_default() == 0
        })
}

const RECONNECT_DELAY: Duration = Duration::from_secs(60);

/// A verified live connection already supplies the current screen. Asking the
/// backend to capture it again races the stream and can tear it down on error.
pub fn needs_capture(ui: &Ui, node: &str) -> bool {
    ui.view != View::Desk
        || ui.preview_offsets.get(node).copied().unwrap_or_default() > 0
        || ui
            .observers
            .get(node)
            .is_none_or(|e| matches!(e.phase, Phase::Ended(_)))
}

fn allow_launch(ui: &mut Ui, node: &str, now: Instant) -> bool {
    ui.desk_attempts
        .retain(|_, last| now.duration_since(*last) < RECONNECT_DELAY);
    if ui.desk_attempts.contains_key(node) || ui.desk_attempts.len() >= PREVIEW_LIMIT {
        return false;
    }
    ui.desk_attempts.insert(node.into(), now);
    true
}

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
        && !ui.snapshot.freshness.starts_with("STALE")
        && !ui.snapshot.freshness.starts_with("CHECKING")
}

/// Invoked only for a successful, authorized backend preview. Keep the
/// snapshot until the observer delivers a frame, or if it can't connect.
pub fn sync(ui: &mut Ui, node: &str, item: &Value) {
    // A scrollback read or late reply must never replace a healthy stream.
    // The local guard checks revocation on every pump independently.
    if ui.embed.as_ref().is_some_and(|e| e.plan.node == node)
        || ui
            .observers
            .get(node)
            .is_some_and(|e| !matches!(e.phase, Phase::Ended(_)))
    {
        return;
    }
    let identity = serde_json::from_value::<TerminalId>(item["observer"].clone()).ok();
    let Some(id) = identity.filter(|id| {
        enabled(ui)
            && item["text"].is_string()
            && ui.preview_targets.iter().any(|key| key == node)
            && ui.terminal_node(node).is_some_and(|n| {
                !n.conflicted
                    && serde_json::from_str::<TerminalId>(&n.terminal_key)
                        .ok()
                        .as_ref()
                        == Some(id)
            })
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
    if id.backend == Backend::Herdr && !allow_launch(ui, node, Instant::now()) {
        return;
    }
    if let Ok(mut observer) = Embed::start(plan, rows, cols) {
        observer.fit_initial_native_frame();
        observer.preview_access = Some(access);
        observer.preview_source = Some(source);
        ui.observers.insert(node.into(), observer);
    }
}

pub fn prune(ui: &mut Ui) {
    if ui.page != WORKSPACES || ui.view != View::Desk {
        ui.desk_attempts.clear();
        ui.desk_switched = None;
    }
    let active = enabled(ui);
    let valid = |node: &str, access: &daedalus_tui::app::pane_access::PreviewAccess| {
        active
            && ui
                .snapshot
                .tree
                .iter()
                .any(|n| n.id == node && !n.conflicted && access.matches(&n.terminal_key))
    };
    ui.desk_frames
        .retain(|node, frame| frame.at.elapsed() < FRAME_TTL && valid(node, &frame.access));
    let mut hidden = Vec::new();
    for (node, stream) in &ui.observers {
        let current = stream
            .preview_access
            .as_ref()
            .is_some_and(|g| valid(node, g));
        if !current || !ui.preview_targets.contains(node) {
            hidden.push((node.clone(), current));
        } else if matches!(stream.phase, Phase::Ended(_)) {
            ui.desk_frames.remove(node);
        }
    }
    if hidden.is_empty() {
        return;
    }
    for (node, current) in hidden {
        let Some(mut stream) = ui.observers.remove(&node) else {
            continue;
        };
        ui.previews.remove(&node);
        // Intentional release is not a failed connection. Keep the retry limit
        // for failed clients even when switching to another workspace.
        if !matches!(stream.phase, Phase::Ended(_)) {
            ui.desk_attempts.remove(&node);
        }
        if current
            && !ui.desk_frames.contains_key(&node)
            && stream.preview_ready()
            && stream.preview_fits()
            && stream.parser.screen().size() == stream.viewport
            && stream.scrollback_rows == 0
            && let Some(mut access) = stream.preview_access.take()
        {
            stream.detach();
            access.disconnect();
            stream.parser.screen_mut().clear_scrollback();
            let screen = std::mem::replace(&mut stream.parser, vt100::Parser::new(1, 1, 0));
            ui.desk_frames.insert(
                node,
                LastFrame {
                    screen,
                    access,
                    at: Instant::now(),
                },
            );
        }
    }
    let mut cells = ui.desk_frames.values().map(LastFrame::cells).sum::<usize>();
    while cells > MAX_CELLS || ui.desk_frames.len() > PREVIEW_LIMIT {
        let Some(oldest) = ui
            .desk_frames
            .iter()
            .min_by_key(|(_, f)| f.at)
            .map(|(key, _)| key.clone())
        else {
            break;
        };
        if let Some(frame) = ui.desk_frames.remove(&oldest) {
            cells -= frame.cells();
        }
    }
}

pub fn pump(ui: &mut Ui) -> bool {
    let mut dirty = false;
    ui.observers.retain(|node, observer| {
        use daedalus_tui::app::pane_access::PreviewDecision;
        match observer.preview_access.as_mut().map(|g| g.check()) {
            Some(PreviewDecision::Allow) => {}
            Some(PreviewDecision::Pause) => return true,
            Some(PreviewDecision::Deny) | None => {
                ui.desk_frames.remove(node);
                ui.previews.insert(
                    node.clone(),
                    crate::model::Preview::new("", "Preview access unavailable"),
                );
                ui.last_preview = None;
                dirty = true;
                return false;
            }
        }
        if !matches!(observer.phase, Phase::Ended(_)) {
            dirty |= observer.pump();
            if observer.preview_ready() && ui.desk_frames.remove(node).is_some() {
                dirty = true;
            }
        }
        true
    });
    dirty
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn herdr_reconnects_are_bounded_by_generation() {
        let mut ui = Ui::default();
        let now = Instant::now();
        assert!(allow_launch(&mut ui, "a", now));
        for n in 1..60 {
            assert!(!allow_launch(&mut ui, "a", now + Duration::from_secs(n)));
        }
        assert!(allow_launch(&mut ui, "b", now));
        assert!(allow_launch(&mut ui, "a", now + RECONNECT_DELAY));
    }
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
