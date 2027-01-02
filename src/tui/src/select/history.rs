//! Keep the selected rows in terminal history coordinates across frame changes.
use crate::model::{RenderedScreen, Ui, View};
use ratatui::{buffer::Buffer, layout::Rect, style::Modifier};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

type Point = (i64, u16);

#[derive(PartialEq)]
struct Line {
    text: String,
    // UTF-8 start of each terminal cell. Both halves of a wide glyph share a start.
    starts: Vec<u32>,
    wraps: bool,
}

impl Line {
    fn read(screen: &vt100::Screen, (row, left): (u16, u16), width: u16, wraps: bool) -> Self {
        let mut text = String::with_capacity(width.into());
        let mut starts = Vec::new();
        for col in left..left.saturating_add(width).min(screen.size().1) {
            let Some(cell) = screen.cell(row, col) else {
                break;
            };
            if cell.is_wide_continuation() {
                starts.push(starts.last().copied().unwrap_or(0));
            } else {
                // Plain ASCII needs no per-cell index.
                if starts.is_empty() && (cell.is_wide() || cell.contents().len() > 1) {
                    starts.extend(0..text.len() as u32);
                }
                if !starts.is_empty() || cell.is_wide() || cell.contents().len() > 1 {
                    starts.push(text.len() as u32);
                }
                if cell.contents().is_empty() {
                    text.push(' ');
                } else {
                    text.push_str(cell.contents());
                }
            }
        }
        if !wraps {
            text.truncate(text.trim_end().len());
            starts.truncate(starts.partition_point(|&i| i < text.len() as u32));
        }
        Self {
            text,
            starts,
            wraps,
        }
    }

    fn bounds(&self, mut left: u16, mut right: u16) -> (u16, u16) {
        let continuation = |x: u16| {
            let i = usize::from(x);
            i > 0 && i < self.starts.len() && self.starts[i] == self.starts[i - 1]
        };
        if continuation(left) {
            left -= 1;
        }
        if continuation(right.saturating_add(1)) {
            right += 1;
        }
        (left, right)
    }

    fn slice(&self, left: u16, right: u16) -> &str {
        let byte = |col: usize| {
            if self.starts.is_empty() {
                return col.min(self.text.len());
            }
            self.starts
                .get(col)
                .map_or(self.text.len(), |i| *i as usize)
        };
        &self.text[byte(left.into())..byte(usize::from(right) + 1)]
    }
}

struct Window {
    rect: Rect,
    lines: Vec<Arc<Line>>,
    offset: Option<i64>,
    native: bool,
}

impl Window {
    fn read(ui: &Ui, (rect, id, map): &RenderedScreen) -> Option<Self> {
        let screen = super::screen(ui, id)?;
        let history = ui.preview_offsets.get(id).copied().unwrap_or_default();
        let offset = if history > 0 {
            Some(i64::from(history))
        } else {
            ui.embed
                .as_ref()
                .filter(|e| e.plan.node == *id && e.plan.adapter == "native-session")
                .map(|e| e.scrollback_rows as i64)
        };
        let lines = map
            .iter()
            .enumerate()
            .map(|(i, &cell)| {
                let wraps = map.get(i + 1).is_some_and(|next| next.0 == cell.0)
                    || screen.row_wrapped(cell.0);
                Arc::new(Line::read(screen, cell, rect.width, wraps))
            })
            .collect();
        Some(Self {
            rect: *rect,
            lines,
            offset,
            native: history == 0 && offset.is_some(),
        })
    }

    // Herdr's terminal.frame transports ANSI cells without a scroll offset.
    // Infer actual displacement from overlapping rows, not wheel counts:
    // applications can consume the wheel, scroll less at a limit, or print
    // new output. Ignore duplicate rows when choosing an alignment.
    fn delta(&self, next: &Self) -> Option<i64> {
        let hint = self.offset.unwrap_or_default() - next.offset.unwrap_or_default();
        if self.native && next.native && hint != 0 {
            return Some(hint);
        }
        if self.lines == next.lines {
            return Some(0);
        }
        let mut positions = HashMap::new();
        for (i, line) in self.lines.iter().enumerate() {
            if !line.text.is_empty() {
                positions
                    .entry(&line.text)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(i as i64));
            }
        }
        let mut votes = BTreeMap::new();
        for (i, line) in next.lines.iter().enumerate() {
            if let Some(Some(old)) = positions.get(&line.text) {
                *votes.entry(old - i as i64).or_insert(0usize) += 1;
            }
        }
        votes
            .into_iter()
            .max_by_key(|(delta, count)| (*count, *delta == hint, *delta == 0))
            .map(|(delta, _)| delta)
            .or_else(|| {
                self.lines
                    .iter()
                    .enumerate()
                    .any(|(i, line)| {
                        !line.text.is_empty()
                            && next.lines.get((i as i64 - hint) as usize) == Some(line)
                    })
                    .then_some(hint)
            })
    }
}

/// Only the active mouse selection owns text. Off-screen rows are retained
/// while selected, never fetched from another pane or read from a later frame.
pub struct History {
    id: String,
    key: String,
    window: Window,
    top: i64,
    aligned: bool,
    anchor: Point,
    head: Point,
    pointer: (u16, u16),
    selected: BTreeMap<i64, Arc<Line>>,
}

impl History {
    pub fn start(ui: &Ui, id: &str, x: u16, y: u16) -> Option<Self> {
        if !matches!(ui.view, View::Desk | View::Focus) {
            return None;
        }
        let hit = ui
            .screens
            .iter()
            .find(|(r, node, _)| node == id && r.contains((x, y).into()))?;
        let window = Window::read(ui, hit)?;
        let anchor = (i64::from(y - window.rect.y), x - window.rect.x);
        let key = ui
            .terminal_node(id)
            .map(|n| n.terminal_key.clone())
            .unwrap_or_default();
        let mut result = Self {
            id: id.into(),
            key,
            window,
            top: 0,
            aligned: true,
            anchor,
            head: anchor,
            pointer: (x, y),
            selected: BTreeMap::new(),
        };
        result.extend(x, y);
        Some(result)
    }

    pub fn extend(&mut self, x: u16, y: u16) {
        let r = self.window.rect;
        self.pointer = (x, y);
        self.head = (
            self.top + i64::from(y.saturating_sub(r.y).min(r.height.saturating_sub(1))),
            x.saturating_sub(r.x).min(r.width.saturating_sub(1)),
        );
        let (start, end) = self.range();
        // Trim only the rows left behind when the drag reverses direction.
        while self
            .selected
            .first_key_value()
            .is_some_and(|(&i, _)| i < start.0)
        {
            self.selected.pop_first();
        }
        while self
            .selected
            .last_key_value()
            .is_some_and(|(&i, _)| i > end.0)
        {
            self.selected.pop_last();
        }
        for (i, line) in self.window.lines.iter().enumerate() {
            let row = self.top + i as i64;
            if (start.0..=end.0).contains(&row) {
                self.selected.entry(row).or_insert_with(|| line.clone());
            }
        }
    }

    fn range(&self) -> (Point, Point) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    fn bounds(&self, row: i64, line: &Line) -> (u16, u16) {
        let (start, end) = self.range();
        line.bounds(
            if row == start.0 { start.1 } else { 0 },
            if row == end.0 {
                end.1
            } else {
                self.window.rect.width - 1
            },
        )
    }

    pub fn text(&self) -> Option<String> {
        let (start, end) = self.range();
        let mut text = String::new();
        for row in start.0..=end.0 {
            let line = self.selected.get(&row)?;
            let (left, right) = self.bounds(row, line);
            let part = line.slice(left, right);
            if row != end.0 && line.wraps {
                text.push_str(part);
            } else {
                text.push_str(part.trim_end());
                if row != end.0 {
                    text.push('\n');
                }
            }
        }
        Some(text)
    }

    pub fn paint(&self, buf: &mut Buffer) {
        if !self.aligned {
            return;
        }
        let rect = self.window.rect;
        for (i, visible) in self.window.lines.iter().enumerate() {
            let row = self.top + i as i64;
            let Some(line) = self.selected.get(&row) else {
                continue;
            };
            let (left, right) = self.bounds(row, line);
            if visible.slice(left, right) != line.slice(left, right) {
                continue;
            }
            for col in left..=right.min(rect.width - 1) {
                buf[(rect.x + col, rect.y + i as u16)]
                    .modifier
                    .insert(Modifier::REVERSED);
            }
        }
    }

    fn update(&mut self, ui: &Ui) -> bool {
        if !matches!(ui.view, View::Desk | View::Focus)
            || ui
                .terminal_node(&self.id)
                .map_or(!self.key.is_empty(), |n| {
                    n.conflicted || n.terminal_key != self.key
                })
        {
            return false;
        }
        let Some(hit) = ui.screens.iter().find(|(_, id, _)| *id == self.id) else {
            return false;
        };
        let Some(next) = Window::read(ui, hit) else {
            return false;
        };
        if self.window.rect.width != next.rect.width {
            return false;
        }
        let Some(delta) = self.window.delta(&next) else {
            // A fast jump may skip a whole screen. Keep the last known
            // reference for the return trip. Never join unrelated pages.
            self.aligned = false;
            return ui.text_drag.is_none();
        };
        self.aligned = true;
        self.top += delta;
        let moved = delta != 0 || self.window.rect != next.rect;
        self.window = next;
        if moved && ui.text_drag.is_some() && ui.selection.is_some() {
            self.extend(self.pointer.0, self.pointer.1);
            let (start, end) = self.range();
            // The clipboard has a separate byte limit. Bound tracking even
            // for a held button and a terminal producing continuous output.
            let cells = self
                .selected
                .len()
                .saturating_mul(usize::from(self.window.rect.width));
            if self.selected.len() as i64 != end.0 - start.0 + 1 || cells > 8 * 1024 * 1024 {
                return false;
            }
        }
        true
    }
}

pub fn refresh(ui: &mut Ui) {
    if let Some(mut history) = ui.selection_history.take() {
        if (ui.selection.is_some() || ui.text_drag.is_some()) && history.update(ui) {
            ui.selection_history = Some(history);
        } else {
            ui.selection = None;
            ui.text_drag = None;
            ui.selection_copied = false;
        }
    }
}
