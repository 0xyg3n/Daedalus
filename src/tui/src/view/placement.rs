//! Destination selection is local to the dialog. Only the opaque option token
//! goes back to the backend, which owns the frozen terminal observations.
use super::hovered;
use crate::{
    model::{Dialog, Node, Ui},
    theme::Tone,
    ui_scroll::Window,
    ui_text::{clean, fit},
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Modifier,
    widgets::{Block, Borders, Clear, Paragraph},
};

fn split(r: Rect, dir: &str) -> (Rect, Rect) {
    let mut old = r;
    let mut new = r;
    if matches!(dir, "left" | "right") {
        old.width = r.width / 2;
        new.x = old.right();
        new.width = r.width - old.width;
    } else {
        old.height = r.height / 2;
        new.y = old.bottom();
        new.height = r.height - old.height;
    }
    if matches!(dir, "left" | "above") {
        (new, old)
    } else {
        (old, new)
    }
}

fn tile(f: &mut Frame, ui: &Ui, r: Rect, label: &str, tone: Tone) {
    if r.is_empty() {
        return;
    }
    let th = ui.theme;
    let style = th.fg(tone);
    let framed = r.height >= 3 && r.width >= 5;
    let mut line = Rect::new(r.x, r.y + r.height / 2, r.width, 1);
    if framed {
        f.render_widget(
            Block::default()
                .borders(Borders::ALL)
                .border_set(th.border())
                .border_style(style)
                .style(th.surface()),
            r,
        );
        line.x += 1;
        line.width -= 2;
    }
    f.render_widget(
        Paragraph::new(fit(&clean(label), line.width as usize, &th))
            .centered()
            .style(style.add_modifier(Modifier::BOLD)),
        line,
    );
}

fn tab_cells<'a>(ui: &'a Ui, target: &'a Node, r: Rect) -> Option<Vec<(&'a Node, Rect)>> {
    let siblings: Vec<_> = ui
        .snapshot
        .tree
        .iter()
        .filter(|n| n.kind == "pane" && n.parent == target.parent)
        .collect();
    if siblings.len() == 1 {
        return Some(vec![(target, r)]);
    }
    let layout = ui.tab_layout(&target.id)?;
    if layout.panes.len() != siblings.len() || layout.geometry().is_none() {
        return None;
    }
    let scale = |v: u16, total: u16, span: u16| {
        (u32::from(v) * u32::from(span) / u32::from(total.max(1))) as u16
    };
    layout
        .panes
        .iter()
        .map(|p| {
            let node = *siblings.iter().find(|n| n.id == p.id)?;
            let x = scale(p.x, layout.width, r.width);
            let y = scale(p.y, layout.height, r.height);
            let w = scale(p.x.saturating_add(p.w), layout.width, r.width).saturating_sub(x);
            let h = scale(p.y.saturating_add(p.h), layout.height, r.height).saturating_sub(y);
            (w >= 3 && h >= 1).then_some((node, Rect::new(r.x + x, r.y + y, w, h)))
        })
        .collect()
}

fn label(dir: &str) -> &'static str {
    match dir {
        "right" => "→ Right",
        "below" => "↓ Below",
        "left" => "← Left",
        "above" => "↑ Above",
        "window" => "+ Window",
        _ => "Auto tile",
    }
}
type Hits = Vec<(Rect, usize)>;
pub(crate) fn preview(
    f: &mut Frame,
    ui: &Ui,
    r: Rect,
    target: &Node,
    dir: &str,
    dialog: Option<&Dialog>,
) -> Hits {
    let mut hits = Vec::new();
    if r.width < 10 || r.height < 4 {
        return hits;
    }
    if dir == "window" || dir == "auto" {
        tile(
            f,
            ui,
            r,
            if dir == "window" {
                "+ New window"
            } else {
                "Auto-tiled in workspace"
            },
            Tone::Ok,
        );
        return hits;
    }
    let cells = tab_cells(ui, target, r);
    let enough = cells.as_ref().is_some_and(|cells| {
        cells.iter().any(|(node, rect)| {
            node.id == target.id && {
                let (a, b) = split(*rect, dir);
                a.width.min(b.width) >= 4 && a.height.min(b.height) >= 1
            }
        })
    });
    let cells = if enough {
        cells.unwrap_or_default()
    } else {
        f.render_widget(
            Paragraph::new("Selected pane only").style(ui.theme.fg(Tone::Warn)),
            Rect::new(r.x, r.y, r.width, 1),
        );
        vec![(target, Rect::new(r.x, r.y + 1, r.width, r.height - 1))]
    };
    for (node, cell) in cells {
        let id = crate::map::pane_identity(node);
        let clickable = dialog.and_then(|d| {
            let index = d
                .locations
                .iter()
                .position(|l| l.key == node.terminal_key)?;
            d.location_index(index, dir)
                .or_else(|| d.location_index(index, "below"))
        });
        if let Some(i) = clickable {
            hits.push((cell, i));
        }
        if node.id == target.id {
            let (old, new) = split(cell, dir);
            tile(f, ui, old, &id, Tone::Accent);
            tile(f, ui, new, "+ NEW", Tone::Ok);
        } else {
            tile(
                f,
                ui,
                cell,
                &id,
                if clickable.is_some() && hovered(ui, cell) {
                    Tone::Text
                } else {
                    Tone::Muted
                },
            );
        }
    }
    hits
}

pub(super) fn draw(f: &mut Frame, area: Rect, ui: &mut Ui) -> bool {
    let Some(d) = ui.dialog.as_mut() else {
        return false;
    };
    d.location_review = None;
    let d = ui.dialog.as_ref().unwrap();
    let Some((dir, index, current)) = d.location(d.selected) else {
        return false;
    };
    if area.width < 54 || area.height < 13 {
        return false;
    }
    let th = ui.theme;
    let (w, h) = (
        area.width.saturating_sub(4).min(110),
        area.height.saturating_sub(2).min(27),
    );
    let r = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    f.render_widget(Clear, r);
    f.render_widget(
        Block::default()
            .borders(Borders::ALL)
            .border_set(th.border())
            .border_style(th.fg(Tone::Accent))
            .style(th.surface())
            .title(format!(" {} ", d.title)),
        r,
    );
    let x = r.x + 2;
    let y = r.y + 1;
    let list_w = ((w - 5) * 2 / 5).min(40);
    let right = x + list_w + 1;
    let map_w = r.right() - right - 2;
    let map = Rect::new(right, y + 2, map_w, h - 7);
    let mut hits = Vec::new();
    let line = |x, y, w| Rect::new(x, y, w, 1);
    let heading = format!("Panes   {} / {}", index + 1, d.locations.len());
    f.render_widget(
        Paragraph::new(heading).style(th.fg(Tone::Muted)),
        line(x, y, list_w),
    );
    let room = ((h - 5) / 2) as usize;
    let window = Window::following(d.locations.len(), room, index);
    for i in window.offset..window.end() {
        let l = &d.locations[i];
        let row = Rect::new(x, y + 1 + 2 * (i - window.offset) as u16, list_w, 2);
        let active = i == index;
        let style = if active {
            th.selected(1.0)
        } else if hovered(ui, row) {
            th.fg(Tone::Accent)
        } else {
            th.fg(Tone::Text)
        };
        let title = format!(
            "{}{}  {}",
            if l.here { "Here · " } else { "" },
            l.id,
            l.title
        );
        let first = fit(&clean(&title), list_w as usize, &th);
        let second = fit(&clean(&l.place), list_w as usize, &th);
        f.render_widget(
            Paragraph::new(first).style(style.add_modifier(Modifier::BOLD)),
            line(x, row.y, list_w),
        );
        f.render_widget(
            Paragraph::new(second).style(if active { style } else { th.fg(Tone::Muted) }),
            line(x, row.y + 1, list_w),
        );
        if let Some(choice) = d
            .location_index(i, dir)
            .or_else(|| d.location_index(i, "below"))
        {
            hits.push((row, choice))
        }
    }
    let target = ui
        .snapshot
        .tree
        .iter()
        .find(|n| n.kind == "pane" && n.terminal_key == current.key);
    let tab = target.and_then(|n| ui.snapshot.tree.iter().find(|t| t.id == n.parent));
    let space = tab.and_then(|t| ui.snapshot.tree.iter().find(|n| n.id == t.parent));
    let title = match (space, tab) {
        (Some(s), Some(t)) if dir != "window" => format!("{} / {}", s.label, t.label),
        _ => current.place.clone(),
    };
    f.render_widget(
        Paragraph::new(fit(&clean(&title), map_w as usize, &th))
            .style(th.fg(Tone::Text).add_modifier(Modifier::BOLD)),
        line(right, y, map_w),
    );
    let summary = match dir {
        "window" => "New window in selected session".to_string(),
        "auto" => "Same workspace · automatic layout".to_string(),
        _ => format!("{}  {}  ·  + NEW", label(dir), current.id),
    };
    f.render_widget(
        Paragraph::new(summary).style(th.fg(Tone::Ok)),
        line(right, y + 1, map_w),
    );
    if let Some(node) = target {
        hits.extend(preview(f, ui, map, node, dir, Some(d)));
    } else {
        tile(f, ui, map, "Layout unavailable", Tone::Muted);
    }
    let choices: Vec<_> = ["below", "right", "window"]
        .iter()
        .filter_map(|s| d.location_index(index, s))
        .collect();
    for (i, &choice) in choices.iter().enumerate() {
        let width = map_w / (choices.len() as u16);
        let button = line(right + i as u16 * width, map.bottom() + 1, width);
        let style = if choice == d.selected {
            th.selected(1.0)
        } else if hovered(ui, button) {
            th.fg(Tone::Text)
        } else {
            th.fg(Tone::Accent)
        };
        let text = if current.native {
            "Auto tile"
        } else {
            label(d.location(choice).unwrap().0)
        };
        f.render_widget(
            Paragraph::new(text)
                .centered()
                .style(style.add_modifier(Modifier::BOLD)),
            button,
        );
        hits.push((button, choice));
    }
    let review = line(r.right() - 13, r.bottom() - 2, 11);
    let footer = if w >= 76 {
        "Click pane or ↑↓ select   ←→ placement   Esc cancel"
    } else {
        "↑↓ pane  ←→ side  Esc cancel"
    };
    f.render_widget(
        Paragraph::new(footer).style(th.fg(Tone::Muted)),
        line(x, r.bottom() - 2, w - 16),
    );
    f.render_widget(
        Paragraph::new(" Review ↵ ")
            .centered()
            .style(if hovered(ui, review) {
                th.selected(1.0)
            } else {
                th.fg(Tone::Accent).add_modifier(Modifier::BOLD)
            }),
        review,
    );
    ui.dialog.as_mut().unwrap().location_review = Some(review);
    ui.dialog_hits = hits;
    true
}
