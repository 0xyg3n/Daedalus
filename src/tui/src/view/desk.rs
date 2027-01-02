//! Workspace rail and tab strip. Only the visible tab requests screen captures.
use super::{hovered, search, workspaces::split_panes};
use crate::{
    model::{AgentState, Layout, LayoutPane, Node, Ui, View},
    theme::{Theme, Tone},
    ui_text::{clean, fit, width},
};
use ratatui::{
    Frame,
    layout::{Position, Rect},
    style::Modifier,
    text::{Line, Span},
    widgets::{Block, Paragraph},
};
use std::collections::{HashMap, HashSet};

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
#[derive(Default)]
pub(crate) struct Rail {
    pub expanded: bool,
    pub right: bool,
    pub panes: bool,
    width: u16,
    split: Option<u16>,
    drag: Option<Drag>,
    area: Rect,
    edge: Rect,
    divider: Rect,
}
#[derive(Clone, Copy)]
enum Drag {
    Width,
    Split,
}

impl Rail {
    pub fn toggle(&mut self) {
        self.expanded = !self.expanded;
        self.drag = None;
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn reset_hits(&mut self) {
        self.area = Rect::default();
        self.edge = Rect::default();
        self.divider = Rect::default();
    }
    pub fn mouse(&mut self, mouse: MouseEvent) -> bool {
        let p = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.drag = if self.edge.contains(p) {
                    Some(Drag::Width)
                } else if self.divider.contains(p) {
                    Some(Drag::Split)
                } else {
                    None
                };
                self.drag.is_some()
            }
            MouseEventKind::Drag(MouseButton::Left) if !self.area.is_empty() => {
                match self.drag {
                    Some(Drag::Width) => {
                        let width = if self.right {
                            self.area.right().saturating_sub(p.x)
                        } else {
                            p.x.saturating_sub(self.area.x) + 1
                        };
                        self.expanded = width >= 12;
                        if self.expanded {
                            self.width = width.clamp(18, 80);
                        }
                    }
                    Some(Drag::Split) => {
                        self.split = Some(
                            ((1000 * u32::from(p.y.saturating_sub(self.area.y))
                                + u32::from(self.area.height) / 2)
                                / u32::from(self.area.height))
                            .min(1000) as u16,
                        )
                    }
                    None => return false,
                }
                true
            }
            MouseEventKind::Up(MouseButton::Left) => self.drag.take().is_some(),
            _ => false,
        }
    }
}

// Order is the urgency of a group. One blocked pane must remain visible
// even when its siblings are still working.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub(super) enum Signal {
    #[default]
    Unknown,
    Idle,
    Stale,
    Running,
    Error,
    Input,
    Blocked,
}
impl Signal {
    pub(super) fn of(node: &Node, now: f64, stale: bool) -> Self {
        if node.conflicted {
            return Self::Unknown;
        }
        if stale {
            return Self::Stale;
        }
        match node.agent_state(now) {
            AgentState::Error => Self::Error,
            AgentState::Waiting if node.needs_input() => Self::Input,
            AgentState::Waiting => Self::Blocked,
            AgentState::Working => Self::Running,
            AgentState::Idle => Self::Idle,
            AgentState::Stale => Self::Stale,
            AgentState::Unknown => Self::Unknown,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Idle => "idle",
            Self::Stale => "stale",
            Self::Running => "working",
            Self::Error => "error",
            Self::Input => "needs input",
            Self::Blocked => "blocked",
        }
    }
    pub(super) fn dot(self, theme: &Theme) -> Span<'static> {
        let (glyph, fallback, tone) = match self {
            Self::Running => ("●", "*", Tone::Warn),
            Self::Blocked => ("●", "!", Tone::Danger),
            Self::Input => ("◉", "?", Tone::Danger),
            Self::Idle => ("○", "o", Tone::Ok),
            Self::Error => ("⊗", "x", Tone::Rose),
            Self::Stale => ("◌", "~", Tone::Muted),
            Self::Unknown => ("·", ".", Tone::Faint),
        };
        Span::styled(
            if theme.color {
                theme.glyph(glyph, fallback)
            } else {
                fallback
            },
            theme.fg(tone),
        )
    }
}

struct Pages<'a> {
    spaces: Vec<(&'a Node, &'a Node)>,
    tabs: Vec<(&'a Node, &'a Node)>,
    panes: Vec<&'a Node>,
    agents: Vec<&'a Node>,
    signals: HashMap<&'a str, Signal>,
    native_numbers: bool,
    current: Option<&'a Node>,
}
impl<'a> Pages<'a> {
    fn new(ui: &'a Ui) -> Self {
        let tree = &ui.snapshot.tree;
        let tiles = ui.tiles();
        let current = tiles
            .get(ui.tile)
            .and_then(|row| row.source)
            .and_then(|i| tree.get(i));
        let visible: HashSet<_> = tiles.iter().filter_map(|row| row.source).collect();
        let mut first = HashMap::new();
        let mut panes = Vec::new();
        let mut agents = Vec::new();
        let mut signals = HashMap::new();
        let now = crate::model::utc_seconds();
        let stale = ui.snapshot.activity_stale(now);
        for (i, node) in tree.iter().enumerate() {
            if node.tile.is_none() {
                continue;
            }
            let signal = Signal::of(node, now, stale);
            signals.insert(node.id.as_str(), signal);
            let parent = signals.entry(node.parent.as_str()).or_default();
            *parent = (*parent).max(signal);
            if !visible.contains(&i) {
                continue;
            }
            if node.is_agent() {
                agents.push(node);
            }
            first.entry(node.parent.as_str()).or_insert(node);
            if current.is_some_and(|p| node.parent == p.parent) {
                panes.push(node);
            }
        }
        let active = current.and_then(|p| tree.iter().find(|tab| tab.id == p.parent));
        let mut tabs = Vec::new();
        let mut projects = HashMap::new();
        for tab in tree {
            if let Some(signal) = signals
                .get(tab.id.as_str())
                .copied()
                .filter(|_| tab.tile.is_none() && !tab.parent.is_empty())
            {
                let parent = signals.entry(tab.parent.as_str()).or_default();
                *parent = (*parent).max(signal);
            }
            if let Some(&pane) = first.get(tab.id.as_str()) {
                projects.entry(tab.parent.as_str()).or_insert(pane);
                if active.is_some_and(|a| a.parent == tab.parent) {
                    tabs.push((tab, pane));
                }
            }
        }
        let spaces: Vec<_> = tree
            .iter()
            .filter_map(|node| projects.get(node.id.as_str()).map(|&pane| (node, pane)))
            .collect();
        let mut numbers = HashSet::new();
        let native_numbers = spaces
            .iter()
            .all(|(node, _)| node.workspace_number > 0 && numbers.insert(node.workspace_number));
        Self {
            agents,
            signals,
            native_numbers,
            spaces,
            tabs,
            panes,
            current,
        }
    }
    fn number(&self, index: usize) -> usize {
        if self.native_numbers {
            self.spaces[index].0.workspace_number
        } else {
            index + 1
        }
    }
    fn signal(&self, node: &Node) -> Signal {
        self.signals
            .get(node.id.as_str())
            .copied()
            .unwrap_or_default()
    }
    fn active(&self, workspace: bool) -> usize {
        let tab = self
            .tabs
            .iter()
            .position(|(t, _)| self.current.is_some_and(|p| p.parent == t.id))
            .unwrap_or(0);
        if workspace {
            self.spaces
                .iter()
                .position(|(s, _)| self.tabs.get(tab).is_some_and(|(t, _)| t.parent == s.id))
                .unwrap_or(0)
        } else {
            tab
        }
    }
}

pub(crate) fn cycle(ui: &mut Ui, workspace: bool, delta: isize) {
    let pages = Pages::new(ui);
    let list = if workspace {
        &pages.spaces
    } else {
        &pages.tabs
    };
    if list.len() < 2 {
        return;
    }
    let next = (pages.active(workspace) as isize + delta).rem_euclid(list.len() as isize) as usize;
    let id = list[next].1.id.clone();
    ui.reveal(&id);
}

pub(crate) fn jump(ui: &mut Ui, number: usize) {
    let pages = Pages::new(ui);
    if let Some((_, (_, pane))) = pages
        .spaces
        .iter()
        .enumerate()
        .find(|(i, _)| pages.number(*i) == number)
    {
        let id = pane.id.clone();
        ui.reveal(&id);
    }
}
pub(crate) fn scroll(ui: &mut Ui, mouse: MouseEvent) -> bool {
    let point = Position::new(mouse.column, mouse.row);
    if !(ui.rail.edge.y..ui.rail.edge.bottom()).contains(&point.y)
        || !(ui.rail.divider.x..ui.rail.divider.right()).contains(&point.x)
    {
        return false;
    }
    let delta = match mouse.kind {
        MouseEventKind::ScrollDown => 1,
        MouseEventKind::ScrollUp => -1,
        _ => return false,
    };
    if point.y < ui.rail.divider.y {
        cycle(ui, true, delta);
        return true;
    }
    let pages = Pages::new(ui);
    let list = if ui.rail.panes {
        &pages.panes
    } else {
        &pages.agents
    };
    if !list.is_empty() {
        let index = list
            .iter()
            .position(|p| pages.current.is_some_and(|c| c.id == p.id));
        let next = index.map_or(0, |i| {
            (i as isize + delta).rem_euclid(list.len() as isize) as usize
        });
        let id = list[next].id.clone();
        ui.reveal(&id);
    }
    true
}
fn control(f: &mut Frame, ui: &mut Ui, rect: Rect, action: &str, text: &str, label: &str) {
    let over = hovered(ui, rect);
    let style = if over {
        ui.theme.selected(1.0)
    } else {
        ui.theme.fg(Tone::Accent)
    };
    f.render_widget(
        Paragraph::new(text)
            .centered()
            .style(style.add_modifier(Modifier::BOLD)),
        rect,
    );
    ui.quick_hits.push((rect, action.into()));
    if over {
        ui.tooltip = Some((rect, label.into()));
    }
}

fn start(index: usize, total: usize, room: usize) -> usize {
    index
        .saturating_sub(room / 2)
        .min(total.saturating_sub(room))
}

pub(super) fn draw(f: &mut Frame, area: Rect, ui: &mut Ui) -> Option<(u16, u16)> {
    let theme = ui.theme;
    let right = ui.rail.right;
    let expanded = ui.rail.expanded;
    let digits = ui
        .snapshot
        .tree
        .iter()
        .map(|n| n.workspace_number)
        .max()
        .unwrap_or(0)
        .max(ui.snapshot.terminals.min(999))
        .max(1)
        .ilog10() as u16
        + 1;
    let compact = 3 + digits.saturating_sub(2);
    let rail_width = if expanded {
        (if ui.rail.width == 0 {
            32
        } else {
            ui.rail.width
        })
        .min(area.width.saturating_sub(25))
    } else {
        compact
    };
    let side = Rect::new(
        if right {
            area.right() - rail_width
        } else {
            area.x
        },
        area.y,
        rail_width,
        area.height,
    );
    let edge = Rect::new(
        if right { side.x - 1 } else { side.right() },
        area.y,
        1,
        area.height,
    );
    let body = Rect::new(
        if right { area.x } else { edge.right() },
        area.y,
        area.width - rail_width - 1,
        area.height,
    );
    let mid =
        ((u32::from(area.height) * u32::from(ui.rail.split.unwrap_or(500)) + 500) / 1000) as u16;
    let split = area.y + mid.clamp(3, area.height - 5);
    let divider = Rect::new(side.x, split, side.width, 1);
    ui.rail.area = area;
    ui.rail.edge = edge;
    ui.rail.divider = divider;
    f.render_widget(Block::default().style(theme.surface()), side);
    let edge_hot = hovered(ui, edge) || matches!(ui.rail.drag, Some(Drag::Width));
    let bar_hot = hovered(ui, divider) || matches!(ui.rail.drag, Some(Drag::Split));
    for y in edge.y..edge.bottom() {
        let symbol = if y == split {
            if right {
                theme.glyph("┣", "+")
            } else {
                theme.glyph("┫", "+")
            }
        } else if y == area.y + area.height / 2 - 1 {
            theme.glyph("╏", ":")
        } else {
            theme.glyph("│", "|")
        };
        let tone = if edge_hot {
            Tone::Accent
        } else if y == split {
            Tone::Violet
        } else {
            Tone::Faint
        };
        f.buffer_mut().set_string(edge.x, y, symbol, theme.fg(tone));
    }
    f.render_widget(
        Paragraph::new(theme.glyph("─", "-").repeat(side.width as usize))
            .style(theme.fg(if bar_hot { Tone::Accent } else { Tone::Violet })),
        divider,
    );
    f.buffer_mut().set_string(
        side.x + side.width / 2,
        split,
        theme.glyph("◆", "+"),
        theme.fg(if bar_hot { Tone::Accent } else { Tone::Violet }),
    );
    if hovered(ui, edge) {
        ui.tooltip = Some((
            Rect::new(edge.x, split, 1, 1),
            "Drag to resize the sidebar".into(),
        ));
    }
    if hovered(ui, divider) {
        ui.tooltip = Some((divider, "Drag to resize the lists".into()));
    }
    let row = |y| Rect::new(side.x, y, side.width, 1);
    let last = side.bottom() - 1;
    if expanded {
        f.render_widget(
            Paragraph::new(" Workspaces")
                .style(theme.fg(Tone::Violet).add_modifier(Modifier::BOLD)),
            row(side.y),
        );
    }
    let arrow = if right == expanded {
        theme.glyph("»", ">")
    } else {
        theme.glyph("«", "<")
    };
    control(
        f,
        ui,
        row(last),
        "sidebar",
        arrow,
        if expanded {
            "Collapse sidebar (\\)"
        } else {
            "Expand sidebar (\\)"
        },
    );
    control(
        f,
        ui,
        row(last - 1),
        "desk.side",
        if expanded {
            if right {
                theme.glyph("← Move left", "< Move left")
            } else {
                theme.glyph("Move right →", "Move right >")
            }
        } else {
            theme.glyph("⇄", "~")
        },
        "Move sidebar to the other side",
    );
    if expanded {
        control(
            f,
            ui,
            row(split + 1),
            "desk.list",
            if ui.rail.panes {
                "Panes  /  agents"
            } else {
                "Agents  /  panes"
            },
            "Switch between agents and panes in this tab",
        );
    }
    let pages = Pages::new(ui);
    let active = pages.active(true);
    let tab = pages.active(false);
    let mut hits = Vec::new();
    let mut scopes = Vec::new();
    let mut tip = None;
    let space_y = side.y + u16::from(expanded);
    let space_room = (split - 1 - space_y) as usize;
    let add_row = row(space_y + pages.spaces.len().min(space_room) as u16);
    let first = start(active, pages.spaces.len(), space_room);
    let row_content = |n: usize, label: &str, signal: Signal, selected: bool, rect: Rect| {
        let style = if selected || hovered(ui, rect) {
            theme.selected(1.0)
        } else {
            theme.fg(Tone::Text)
        };
        let number = if expanded {
            format!(" {n:>2} ")
        } else {
            format!("{n:<width$}", width = (side.width - 1) as usize)
        };
        let mut spans = vec![
            Span::styled(
                number,
                theme.fg(if selected { Tone::Accent } else { Tone::Muted }),
            ),
            signal.dot(&theme),
        ];
        if expanded {
            let state = signal.label();
            let show_state = side.width >= 28;
            let reserved = if show_state { state.len() + 2 } else { 1 };
            let room = (side.width as usize).saturating_sub(6 + reserved);
            let name = fit(&clean(label), room, &theme);
            let gap = room.saturating_sub(width(&name));
            spans.push(Span::raw(format!(" {name}")));
            if show_state {
                spans.push(Span::styled(
                    format!("{} {state}", " ".repeat(gap)),
                    theme.fg(Tone::Muted),
                ));
            }
        }
        Paragraph::new(Line::from(spans)).style(style)
    };
    for (i, (space, pane)) in pages.spaces.iter().enumerate().skip(first).take(space_room) {
        let rect = row(space_y + (i - first) as u16);
        let number = pages.number(i);
        let signal = pages.signal(space);
        f.render_widget(
            row_content(number, &space.label, signal, i == active, rect),
            rect,
        );
        if hovered(ui, rect) {
            tip = Some((
                rect,
                format!(
                    "Workspace {number} · {} · {}",
                    clean(&space.label),
                    signal.label()
                ),
            ));
        }
        let target = if i == active {
            pages.current.unwrap_or(pane)
        } else {
            pane
        };
        hits.push((rect, target.id.clone()));
        scopes.push((rect, space.id.clone()));
    }
    let list = if ui.rail.panes {
        &pages.panes
    } else {
        &pages.agents
    };
    let top = split + 1 + u16::from(expanded);
    let room = (last - 1).saturating_sub(top) as usize;
    let selected = list
        .iter()
        .position(|p| pages.current.is_some_and(|c| c.id == p.id));
    let first = start(selected.unwrap_or(0), list.len(), room);
    for (i, pane) in list.iter().enumerate().skip(first).take(room) {
        let rect = row(top + (i - first) as u16);
        let signal = pages.signal(pane);
        let tile = pane.tile.as_ref().unwrap();
        let name = if tile.title.is_empty() {
            &pane.label
        } else {
            &tile.title
        };
        f.render_widget(
            row_content(i + 1, name, signal, Some(i) == selected, rect),
            rect,
        );
        if hovered(ui, rect) {
            tip = Some((
                rect,
                format!(
                    "{} · {} · {}",
                    clean(&tile.place),
                    clean(name),
                    signal.label()
                ),
            ));
        }
        hits.push((rect, pane.id.clone()));
    }
    let mut x = body.x;
    let button = if body.width >= 21 { 6 } else { 0 };
    let fork = if body.width >= 30 && pages.current.is_some_and(|p| p.is_agent() && !p.conflicted) {
        8
    } else {
        0
    };
    let cube = if body.width >= 40 { 6 } else { 0 };
    let room = (body.width - 3 - button - fork - cube) as usize;
    let count = (room / 12).max(1);
    let first = start(tab, pages.tabs.len(), count);
    let cap = (room / pages.tabs.len().min(count).max(1)).min(26);
    for (i, (group, pane)) in pages.tabs.iter().enumerate().skip(first).take(count) {
        let title = fit(&clean(&group.label), cap.saturating_sub(7), &theme);
        let label = format!(" {} {title} ", i + 1);
        let w = (width(&label) as u16 + 2).min(body.right() - x - 3 - button - fork - cube);
        let rect = Rect::new(x, body.y, w, 1);
        let style = if tab == i {
            theme.selected(1.0).add_modifier(Modifier::BOLD)
        } else if hovered(ui, rect) {
            theme.fg(Tone::Accent)
        } else {
            theme.fg(Tone::Muted)
        };
        let signal = pages.signal(group);
        let end = if i == tab {
            theme.glyph("▏", "|")
        } else {
            theme.glyph("│", "|")
        };
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::raw(label),
                signal.dot(&theme),
                Span::styled(end, theme.fg(Tone::Faint)),
            ]))
            .style(style),
            rect,
        );
        if hovered(ui, rect) {
            tip = Some((
                rect,
                format!("{} · {}", clean(&group.label), signal.label()),
            ));
        }
        let target = if i == tab {
            pages.current.unwrap_or(pane)
        } else {
            pane
        };
        hits.push((rect, target.id.clone()));
        scopes.push((rect, group.id.clone()));
        x += w;
    }
    let current = pages.current.map(|n| n.id.clone());
    let native = current
        .as_deref()
        .and_then(|id| ui.tab_layout(id))
        .filter(|layout| {
            layout.panes.len() == pages.panes.len()
                && layout.geometry().is_some()
                && pages
                    .panes
                    .iter()
                    .all(|node| layout.panes.iter().any(|pane| pane.id == node.id))
        })
        .cloned();
    let fallback: Vec<_> = if native.is_none() {
        pages.panes.iter().map(|pane| pane.id.clone()).collect()
    } else {
        Vec::new()
    };
    let can_add = pages.current.is_some_and(|node| node.backend != "native");
    let native_fork = pages.current.is_some_and(|p| p.backend == "native");
    let mut right_edge = body.right() - button - fork - cube;
    if ui.settings.agent_session_ids
        && let Some(sid) = pages.current.and_then(super::agent_session_label)
        && width(&sid) + 5 <= (right_edge - x) as usize
    {
        right_edge -= width(&sid) as u16 + 2;
        f.render_widget(
            Paragraph::new(sid)
                .right_aligned()
                .style(theme.fg(Tone::Muted)),
            Rect::new(
                x + 4,
                body.y,
                body.right() - button - fork - cube - x - 5,
                1,
            ),
        );
    }
    if button > 0 {
        let rect = Rect::new(body.right() - button, body.y, button, 1);
        let style = if hovered(ui, rect) {
            theme.selected(1.0)
        } else {
            theme.fg(Tone::Accent)
        };
        f.render_widget(
            Paragraph::new(" Tree ").style(style.add_modifier(Modifier::BOLD)),
            rect,
        );
        ui.view_hits.push((rect, View::Tree));
    }
    if cube > 0 {
        let rect = Rect::new(body.right() - button - cube, body.y, cube, 1);
        let style = if hovered(ui, rect) {
            theme.selected(1.0)
        } else {
            theme.fg(Tone::Violet)
        };
        f.render_widget(
            Paragraph::new(" Cube ").style(style.add_modifier(Modifier::BOLD)),
            rect,
        );
        ui.view_hits.push((rect, View::Cube));
    }
    if tip.is_some() {
        ui.tooltip = tip;
    }
    ui.tree_hits = hits;
    ui.desk_scopes = scopes;
    ui.tile_columns = 1;
    ui.tiles_per_page = space_room;
    let over = hovered(ui, add_row);
    let add_style = if over {
        theme.selected(1.0)
    } else {
        theme.fg(Tone::Accent)
    };
    f.render_widget(
        Paragraph::new(if expanded { "  + New shell" } else { "+" })
            .style(add_style.add_modifier(Modifier::BOLD)),
        add_row,
    );
    ui.quick_hits.push((add_row, "project.home-shell".into()));
    if over {
        ui.tooltip = Some((add_row, "New workspace · shell in ~   n for options".into()));
    }
    if fork > 0 {
        control(
            f,
            ui,
            Rect::new(body.right() - button - fork - cube, body.y, fork, 1),
            "terminal.quick-fork",
            if native_fork { "Fork +" } else { "Fork ↓" },
            if native_fork {
                "Quick fork in this workspace"
            } else {
                "Quick fork below the selected pane · same tab and profile"
            },
        );
    }
    if can_add {
        control(
            f,
            ui,
            Rect::new(x, body.y, 3, 1),
            "terminal.new-tab",
            "+",
            "New tab (+)",
        );
    }
    // Keep the hovered number, indicator or button visible under the pointer.
    if let Some((at, label)) = ui.tooltip.as_mut() {
        if at.x == edge.x || (side.x..side.right()).contains(&at.x) {
            // The first border is stable across workspaces. Never flash the
            // sidebar label over the terminal row beside the pointer.
            at.y = body.y + 1;
            *label = fit(label, body.width.saturating_sub(2) as usize, &theme);
            at.x = if right {
                body.right().saturating_sub(width(label) as u16 + 2)
            } else {
                body.x
            };
        } else if at.y == body.y {
            at.y += 1;
        }
    }
    let totals = [
        (ui.snapshot.terminals, "terminals", Tone::Muted),
        (ui.snapshot.checkpoints, "checkpoints", Tone::Muted),
        (
            ui.snapshot.warnings,
            "warnings",
            if ui.snapshot.warnings > 0 {
                Tone::Warn
            } else {
                Tone::Muted
            },
        ),
    ];
    for (index, (n, name, tone)) in totals.into_iter().enumerate() {
        if index > 0 && (!ui.prefs.vitals || n == 0) {
            continue;
        }
        let text = format!(" {n} {name} ");
        let w = text.len() as u16;
        if right_edge.saturating_sub(x + 3) < w {
            continue;
        }
        right_edge -= w;
        let rect = Rect::new(right_edge, body.y, w, 1);
        f.render_widget(Paragraph::new(text).style(theme.fg(tone)), rect);
        if index != 0 {
            ui.nav_hits.push((rect, if index == 1 { 2 } else { 6 }));
        }
    }
    let mut screen = Rect::new(body.x, body.y + 1, body.width, body.height - 1);
    if ui.searching || !ui.filter.is_empty() {
        search(
            f,
            Rect::new(screen.x, screen.y, screen.width, 1),
            ui,
            "panes",
        );
        screen.y += 1;
        screen.height -= 1;
    }
    let Some(id) = current else {
        let hint = if ui.filter.is_empty() {
            " + opens a shell in ~. Press n for more options."
        } else {
            " No matching panes. Esc clears the search."
        };
        f.render_widget(
            Paragraph::new(vec![
                Line::from(""),
                Line::from(" LIVE TOPOLOGY"),
                Line::from(format!(" {} terminals", ui.snapshot.terminals)),
                Line::from(""),
                Line::from(hint),
            ])
            .style(theme.fg(Tone::Muted)),
            screen,
        );
        ui.previews.clear();
        return None;
    };
    let synthetic = native.is_none();
    let layout = native.unwrap_or_else(|| {
        // A tab can arrive before its backend has published split geometry.
        let bounds = Rect::new(0, 0, screen.width, screen.height);
        let panes = daedalus_tui::core::map_layout::Tiling::balanced(&fallback, bounds)
            .and_then(|tree| tree.project(bounds, (4, 3)))
            .map(|projection| projection.panes)
            .unwrap_or_else(|| vec![(id.clone(), bounds)])
            .into_iter()
            .map(|(key, r)| LayoutPane {
                focused: key == id,
                id: key,
                x: r.x,
                y: r.y,
                w: r.width,
                h: r.height,
            })
            .collect();
        Layout {
            width: screen.width,
            height: screen.height,
            zoomed: false,
            panes,
        }
    });
    let cursor = split_panes(f, screen, ui, &layout, &id);
    if synthetic {
        ui.pane_dividers.clear();
    }
    // Drop offscreen VT grids when switching tabs, including old Wall captures.
    if ui.previews.len() > ui.preview_targets.len() || ui.preview_targets != ui.preview_sent {
        let visible: HashSet<_> = ui.preview_targets.iter().collect();
        ui.previews.retain(|pane, _| visible.contains(pane));
    }
    cursor
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Tile, WORKSPACES};
    use ratatui::{Terminal, backend::TestBackend};

    fn fixture() -> Ui {
        let mut ui = Ui {
            page: WORKSPACES,
            view: View::Desk,
            ..Default::default()
        };
        ui.snapshot.demo = true;
        for (id, parent, state) in [
            ("project", "", ""),
            ("one", "project", ""),
            ("a", "one", "working"),
            ("two", "project", ""),
            ("b", "two", "blocked"),
            ("other", "", ""),
            ("three", "other", ""),
            ("c", "three", "idle"),
        ] {
            let pane = !state.is_empty();
            ui.snapshot.tree.push(Node {
                id: id.into(),
                label: id.into(),
                parent: parent.into(),
                workspace_number: match id {
                    "project" => 2,
                    "other" => 8,
                    _ => 0,
                },
                agent: pane,
                kind: if pane { "pane" } else { "group" }.into(),
                state: state.into(),
                tile: pane.then(Tile::default),
                ..Node::default()
            });
        }
        ui.reveal("a");
        ui
    }

    #[test]
    fn desk_header_keeps_the_exact_pane_id_when_the_title_is_compacted() {
        let mut ui = fixture();
        let pane = &mut ui.snapshot.tree[2];
        pane.parts = vec![("w7:p19".into(), "id".into())];
        pane.tile.as_mut().unwrap().title = "reviewer · claude".into();
        let mut terminal = Terminal::new(TestBackend::new(110, 24)).unwrap();
        terminal
            .draw(|frame| {
                draw(frame, frame.area(), &mut ui);
            })
            .unwrap();
        let cells = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert_eq!(cells.matches("w7:p19").count(), 1);
    }
    #[test]
    fn desk_signals_cover_hidden_tabs_and_expire() {
        let mut ui = fixture();
        let pages = Pages::new(&ui);
        assert_eq!(pages.signal(&ui.snapshot.tree[0]), Signal::Blocked);
        assert_eq!(pages.signal(&ui.snapshot.tree[1]), Signal::Running);
        assert_eq!(pages.number(1), 8);
        assert_eq!(pages.agents.len(), 3);
        assert_eq!(pages.panes.len(), 1);
        for (state, wanted) in [
            ("awaiting_input", Signal::Input),
            ("permission_required", Signal::Input),
            ("idle", Signal::Running),
            ("failed", Signal::Error),
        ] {
            ui.snapshot.tree[4].state = state.into();
            assert_eq!(Pages::new(&ui).signal(&ui.snapshot.tree[0]), wanted);
        }
        ui.snapshot.demo = false;
        ui.snapshot.freshness = "STALE".into();
        assert_eq!(Pages::new(&ui).signal(&ui.snapshot.tree[0]), Signal::Stale);
    }

    #[test]
    fn desk_compact_dots_use_native_numbers_and_dragging_preserves_selection() {
        let mut ui = fixture();
        let mut term = Terminal::new(TestBackend::new(120, 36)).unwrap();
        let paint = |term: &mut Terminal<TestBackend>, ui: &mut Ui| {
            term.draw(|f| super::super::draw(f, ui)).unwrap();
        };
        paint(&mut term, &mut ui);
        let buf = term.backend().buffer();
        assert_eq!(buf[(0, 2)].symbol(), "2");
        assert_eq!(buf[(2, 2)].symbol(), "●");
        assert_eq!(buf[(2, 2)].fg, ui.theme.fg(Tone::Danger).fg.unwrap());
        assert_eq!(buf[(2, 3)].symbol(), "○");
        assert_eq!(buf[(2, 3)].fg, ui.theme.fg(Tone::Ok).fg.unwrap());
        let lower = ui.rail.divider.y + 1;
        assert_eq!(buf[(2, lower)].fg, ui.theme.fg(Tone::Warn).fg.unwrap());
        let drag = |ui: &mut Ui, x, y, x2, y2| {
            let left = MouseButton::Left;
            for (kind, column, row) in [
                (MouseEventKind::Down(left), x, y),
                (MouseEventKind::Drag(left), x2, y2),
                (MouseEventKind::Up(left), x2, y2),
            ] {
                crate::mouse_event(
                    ui,
                    MouseEvent {
                        kind,
                        column,
                        row,
                        modifiers: crossterm::event::KeyModifiers::NONE,
                    },
                );
            }
        };
        drag(&mut ui, 3, 7, 32, 7);
        paint(&mut term, &mut ui);
        assert!(ui.rail.expanded);
        assert_eq!(ui.rail.edge.x, 33);
        let mid = ui.rail.divider.y;
        drag(&mut ui, 2, mid, 2, mid - 4);
        paint(&mut term, &mut ui);
        assert_eq!(ui.rail.divider.y, mid - 4);
        ui.rail.right = true;
        paint(&mut term, &mut ui);
        let x = ui.rail.edge.x;
        drag(&mut ui, x, 7, 118, 7);
        paint(&mut term, &mut ui);
        assert!(!ui.rail.expanded);
        assert_eq!(ui.selected_terminal().as_deref(), Some("a"));
        jump(&mut ui, 8);
        assert_eq!(ui.selected_terminal().as_deref(), Some("c"));
    }
}
