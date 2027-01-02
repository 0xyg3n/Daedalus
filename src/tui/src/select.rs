//! Text selection over every drawn terminal screen.
//!
//! In Desk and Focus, releasing a drag copies the selection. Shift+drag
//! selects even when the program inside wants the
//! mouse. Ctrl+C copies the selection; with nothing selected it keeps its
//! other meaning. Ctrl+V pastes into an attached terminal on Windows.
mod history;
use crate::model::{Ui, View};
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
pub use history::{History, refresh};
use ratatui::{buffer::Buffer, style::Modifier};

/// Map a screen cell to a terminal id and a source row and column.
pub fn cell_at(ui: &Ui, column: u16, row: u16) -> Option<(String, (u16, u16))> {
    if ui.view == crate::model::View::Map {
        let point = ratatui::layout::Position::new(column, row);
        let top = ui
            .tile_hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(point))
            .and_then(|(_, i)| ui.tiles().get(*i).map(|t| t.id.clone()))?;
        let (rect, id, rows) = ui
            .screens
            .iter()
            .rev()
            .find(|(r, id, _)| *id == top && r.contains(point))?;
        let &(src_row, left) = rows.get(usize::from(row - rect.y))?;
        return Some((id.clone(), (src_row, left.saturating_add(column - rect.x))));
    }
    let mut best: Option<(u32, String, (u16, u16))> = None;
    for (rect, id, rows) in &ui.screens {
        if column < rect.x || row < rect.y || column >= rect.right() || row >= rect.bottom() {
            continue;
        }
        let Some(&(src_row, left)) = rows.get(usize::from(row - rect.y)) else {
            continue;
        };
        let cell = (src_row, left.saturating_add(column - rect.x));
        let area = u32::from(rect.width) * u32::from(rect.height);
        if best.as_ref().is_none_or(|(size, _, _)| area < *size) {
            best = Some((area, id.clone(), cell));
        }
    }
    best.map(|(_, id, cell)| (id, cell))
}

/// Copy from the exact screen that supplied the highlighted cells.
pub fn copy(ui: &mut Ui) -> bool {
    let Some(text) = text(ui).filter(|s| !s.trim().is_empty()) else {
        return false;
    };
    match crate::clipboard::write(&text, ui.settings.clipboard_write_limit_bytes as usize) {
        Ok(status) => {
            ui.status = status.into();
            ui.status_error = false;
        }
        Err(message) => {
            ui.status = message.into();
            ui.status_error = true;
        }
    }
    true
}

fn token(screen: &vt100::Screen, (row, col): (u16, u16)) -> Option<(u16, u16)> {
    let member = |x| {
        screen.cell(row, x).is_some_and(|c| {
            c.is_wide_continuation()
                || c.contents().chars().next().is_some_and(|ch| {
                    !ch.is_whitespace() && !"|()[]{},;!（）：、。，\"'`".contains(ch)
                })
        })
    };
    if !member(col) {
        return None;
    }
    let (mut left, mut right) = (col, col);
    while left > 0 && member(left - 1) {
        left -= 1;
    }
    while right + 1 < screen.size().1 && member(right + 1) {
        right += 1;
    }
    Some((left, right))
}

/// A single click can focus and operate an already visible Herdr control.
/// It is valid only for the same live surface after attach authorization.
pub struct AttachClick {
    node: String,
    cell: (u16, u16),
    point: (u16, u16),
    size: (u16, u16),
    at: std::time::Instant,
}
impl AttachClick {
    pub fn deliver(self, ui: &Ui, stream: &mut crate::embed::Embed) {
        if ui.view == View::Desk
            && ui.page == crate::model::WORKSPACES
            && self.node == stream.plan.node
            && self.at.elapsed() < std::time::Duration::from_millis(500)
            && self.size == stream.parser.screen().size()
            && ui
                .preview_offsets
                .get(&self.node)
                .copied()
                .unwrap_or_default()
                == 0
            && cell_at(ui, self.point.0, self.point.1) == Some((self.node, self.cell))
        {
            stream.herdr_click(self.cell, KeyModifiers::NONE);
        }
    }
}

/// A Desk click enters the pane on release. A drag must never attach the
/// background terminal, send it input, or change the pane being typed into.
pub fn desk_release(ui: &mut Ui, event: MouseEvent) -> Option<crate::Step> {
    if !matches!(ui.view, View::Desk | View::Focus)
        || event.kind != MouseEventKind::Up(MouseButton::Left)
    {
        return None;
    }
    let (id, anchor) = ui.text_drag.take()?;
    let hit = cell_at(ui, event.column, event.row);
    let same = hit.as_ref().is_some_and(|(node, _)| node == &id);
    if !ui.screens.iter().any(|(_, node, _)| node == &id) {
        ui.selection = None;
        return Some(crate::Step::Continue);
    }
    if let Some((_, cell)) = hit.filter(|(_, cell)| same && *cell != anchor) {
        ui.selection = Some((id.clone(), anchor, cell));
    }
    if ui.selection.is_some() {
        if same && let Some(history) = ui.selection_history.as_mut() {
            history.extend(event.column, event.row);
        }
        ui.text_click = None;
        ui.selection_copied = copy(ui) && !ui.status_error;
        return Some(crate::Step::Continue);
    }
    ui.selection_history = None;
    if !same || event.modifiers.contains(KeyModifiers::SHIFT) {
        return Some(crate::Step::Continue);
    }
    let sent = ui
        .embed
        .as_mut()
        .is_some_and(|e| e.plan.node == id && e.herdr_click(anchor, event.modifiers));
    if !event.modifiers.is_empty() {
        return Some(crate::Step::Continue);
    }
    let double = ui.text_click.take().is_some_and(|(node, cell, at)| {
        node == id
            && cell == anchor
            && at.elapsed() < std::time::Duration::from_millis(ui.settings.double_click_ms)
    });
    if double {
        if let Some((left, right)) = screen(ui, &id).and_then(|s| token(s, anchor)) {
            let x = event.column.saturating_sub(anchor.1 - left);
            ui.selection_history = History::start(ui, &id, x, event.row);
            if let Some(history) = ui.selection_history.as_mut() {
                history.extend(event.column.saturating_add(right - anchor.1), event.row);
            }
            ui.selection = Some((id, (anchor.0, left), (anchor.0, right)));
            ui.selection_copied = copy(ui) && !ui.status_error;
        }
        return Some(crate::Step::Continue);
    }
    ui.text_click = Some((id.clone(), anchor, std::time::Instant::now()));
    if sent || ui.view == View::Focus {
        return Some(crate::Step::Continue);
    }
    ui.desk_scope = None;
    ui.reveal(&id);
    if ui.selected_terminal().as_deref() != Some(&id) {
        return Some(crate::Step::Continue);
    }
    let step = crate::quick_action(ui, "terminal.attach");
    if matches!(step, crate::Step::Send(_))
        && !ui.action_pending
        && ui.preview_offsets.get(&id).copied().unwrap_or_default() == 0
        && !ui.desk_frames.contains_key(&id)
        && let Some(stream) = ui.observers.get(&id)
        && stream.preview_ready()
        && stream.preview_fits()
        && stream.plan.adapter == "herdr-session"
    {
        ui.attach_click = Some(AttachClick {
            node: id,
            cell: anchor,
            point: (event.column, event.row),
            size: stream.parser.screen().size(),
            at: std::time::Instant::now(),
        });
    }
    Some(step)
}

/// A wheel event can be the first movement of a held selection. Keep the
/// starting row and never turn its eventual release into an application click.
pub fn wheel(ui: &mut Ui, id: &str, mouse: MouseEvent) {
    if let Some((node, anchor)) = &ui.text_drag
        && node == id
        && let Some(history) = ui.selection_history.as_mut()
    {
        history.extend(mouse.column, mouse.row);
        ui.selection
            .get_or_insert_with(|| (node.clone(), *anchor, *anchor));
    }
}

/// Own a drag that is selecting text. A plain click still reaches the view.
pub fn mouse(ui: &mut Ui, mouse: MouseEvent) -> bool {
    let shift = mouse.modifiers.contains(KeyModifiers::SHIFT);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            ui.selection_history = None;
            ui.selection_copied = false;
            let Some((id, cell)) = cell_at(ui, mouse.column, mouse.row) else {
                ui.text_drag = None;
                ui.selection = None;
                return false;
            };
            ui.selection = None;
            if shift || !app_wants_mouse(ui, mouse.column, mouse.row) {
                ui.selection_history = History::start(ui, &id, mouse.column, mouse.row);
                ui.text_drag = Some((id.clone(), cell));
                if shift {
                    ui.selection = Some((id, cell, cell));
                    return true;
                }
            } else {
                ui.text_drag = None;
            }
            false
        }
        MouseEventKind::Drag(MouseButton::Left) => {
            let Some((id, anchor)) = ui.text_drag.clone() else {
                return false;
            };
            let Some((hit, cell)) = cell_at(ui, mouse.column, mouse.row) else {
                return true;
            };
            if hit == id {
                if let Some(history) = ui.selection_history.as_mut() {
                    history.extend(mouse.column, mouse.row);
                }
                ui.selection = Some((id, anchor, cell));
            }
            true
        }
        MouseEventKind::Up(MouseButton::Left) => {
            ui.text_drag = None;
            false
        }
        _ => false,
    }
}

fn screen<'a>(ui: &'a Ui, id: &str) -> Option<&'a vt100::Screen> {
    if ui.view == View::Desk && ui.preview_offsets.get(id).copied().unwrap_or_default() > 0 {
        return ui.previews.get(id).map(|p| p.screen.screen());
    }
    if let Some(embed) = ui.embed.as_ref().filter(|embed| embed.plan.node == id) {
        return Some(embed.parser.screen());
    }
    if ui.view == View::Desk
        && let Some(frame) = ui.desk_frames.get(id)
    {
        return Some(frame.screen.screen());
    }
    if ui.view == View::Desk
        && let Some(observer) = ui.observers.get(id).filter(|e| e.preview_ready())
    {
        return Some(observer.parser.screen());
    }
    ui.previews.get(id).map(|preview| preview.screen.screen())
}

/// The selected text, or nothing when its terminal screen is unavailable.
pub fn text(ui: &Ui) -> Option<String> {
    let (id, anchor, head) = ui.selection.as_ref()?;
    if let Some(history) = ui.selection_history.as_ref() {
        return history.text();
    }
    Some(copy_text(screen(ui, id)?, *anchor, *head))
}

pub fn paint(buf: &mut Buffer, ui: &Ui) {
    let Some((id, anchor, head)) = ui.selection.as_ref() else {
        return;
    };
    if let Some(history) = ui.selection_history.as_ref() {
        return history.paint(buf);
    }
    let (start, end) = screen(ui, id).map_or_else(
        || ordered(*anchor, *head),
        |screen| range(screen, *anchor, *head),
    );
    // Resolve the selected card once; painting cells must not rebuild the tile list.
    let occluders = if ui.view == crate::model::View::Map {
        let tiles = ui.tiles();
        let Some(layer) = ui
            .tile_hits
            .iter()
            .position(|(_, index)| tiles.get(*index).is_some_and(|t| t.id == *id))
        else {
            return;
        };
        &ui.tile_hits[layer + 1..]
    } else {
        &[]
    };
    for (rect, screen_id, rows) in &ui.screens {
        if screen_id != id {
            continue;
        }
        for (i, &(src_row, left)) in rows.iter().enumerate() {
            let y = rect.y + i as u16;
            if y >= rect.bottom() {
                break;
            }
            for x in 0..rect.width {
                let col = left.saturating_add(x);
                if (src_row, col) >= start
                    && (src_row, col) <= end
                    && !occluders
                        .iter()
                        .any(|(r, _)| r.contains(ratatui::layout::Position::new(rect.x + x, y)))
                {
                    buf[(rect.x + x, y)].modifier.insert(Modifier::REVERSED);
                }
            }
        }
    }
}

fn app_wants_mouse(ui: &Ui, column: u16, row: u16) -> bool {
    let Some(embed) = ui.embed.as_ref() else {
        return false;
    };
    if !embed.reports_mouse() {
        return false;
    }
    let Some((x, y, w, h)) = embed.origin else {
        return false;
    };
    column >= x && row >= y && column < x + w && row < y + h
}

fn ordered(a: (u16, u16), b: (u16, u16)) -> ((u16, u16), (u16, u16)) {
    if a <= b { (a, b) } else { (b, a) }
}

fn range(screen: &vt100::Screen, anchor: (u16, u16), head: (u16, u16)) -> ((u16, u16), (u16, u16)) {
    let (mut start, mut end) = ordered(anchor, head);
    if screen
        .cell(start.0, start.1)
        .is_some_and(vt100::Cell::is_wide_continuation)
    {
        start.1 = start.1.saturating_sub(1);
    }
    if screen.cell(end.0, end.1).is_some_and(vt100::Cell::is_wide) {
        end.1 = end.1.saturating_add(1);
    }
    (start, end)
}

/// Copy inclusive cells, joining soft wraps and retaining explicit line breaks.
/// Either half of a wide character selects that whole character.
pub fn copy_text(screen: &vt100::Screen, anchor: (u16, u16), head: (u16, u16)) -> String {
    let (start, end) = range(screen, anchor, head);
    let mut text = String::new();
    for row in start.0..=end.0 {
        let from = if row == start.0 { start.1 } else { 0 };
        let to = if row == end.0 {
            end.1
        } else {
            screen.size().1.saturating_sub(1)
        };
        let mut line = String::new();
        let mut col = from;
        while col <= to {
            let Some(cell) = screen.cell(row, col) else {
                break;
            };
            if cell.is_wide_continuation() {
                col += 1;
                continue;
            }
            let contents = cell.contents();
            if contents.is_empty() {
                line.push(' ');
            } else {
                line.push_str(contents);
            }
            col += if cell.is_wide() { 2 } else { 1 };
        }
        let wrapped = row < end.0 && screen.row_wrapped(row);
        text.push_str(if wrapped { &line } else { line.trim_end() });
        if row < end.0 && !wrapped {
            text.push('\n');
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyModifiers, MouseEvent};
    use ratatui::layout::Rect;

    fn event(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn a_drag_selects_text_and_a_click_clears_it() {
        let mut ui = Ui::default();
        ui.screens
            .push((Rect::new(2, 3, 10, 2), "a".into(), vec![(0, 0), (1, 0)]));
        assert!(!mouse(
            &mut ui,
            event(MouseEventKind::Down(MouseButton::Left), 4, 3)
        ));
        assert!(mouse(
            &mut ui,
            event(MouseEventKind::Drag(MouseButton::Left), 8, 4)
        ));
        assert_eq!(ui.selection, Some(("a".into(), (0, 2), (1, 6))));
        mouse(
            &mut ui,
            event(MouseEventKind::Down(MouseButton::Left), 0, 0),
        );
        assert!(ui.selection.is_none());
    }

    fn viewport(ui: &mut Ui, lines: &str) {
        let preview = crate::model::Preview::new(lines, "");
        ui.screens = vec![(
            Rect::new(0, 0, 12, preview.lines),
            "a".into(),
            (0..preview.lines).map(|row| (row, 0)).collect(),
        )];
        ui.previews.insert("a".into(), preview);
        refresh(ui);
    }

    fn highlight(ui: &Ui, x: u16, y: u16) -> bool {
        let mut buf = Buffer::empty(Rect::new(0, 0, 12, 5));
        paint(&mut buf, ui);
        buf[(x, y)].modifier.contains(Modifier::REVERSED)
    }

    #[test]
    fn retained_selection_follows_output_and_reappears_after_a_page_jump() {
        let mut ui = Ui {
            view: View::Desk,
            ..Ui::default()
        };
        viewport(&mut ui, "same\nold\nsame\ntarget\nlast");
        let left = MouseButton::Left;
        mouse(&mut ui, event(MouseEventKind::Down(left), 0, 3));
        mouse(&mut ui, event(MouseEventKind::Drag(left), 5, 3));
        desk_release(&mut ui, event(MouseEventKind::Up(left), 5, 3));
        assert!(ui.selection_copied);
        viewport(&mut ui, "old\nsame\ntarget\nlast\nnext");
        assert!(highlight(&ui, 0, 2));
        assert!(!highlight(&ui, 0, 3));
        viewport(&mut ui, "A\nB\nC\nD\nE");
        assert!(!(0..5).any(|i| highlight(&ui, 0, i)));
        assert_eq!(text(&ui).as_deref(), Some("target"));
        viewport(&mut ui, "same\nold\nsame\ntarget\nlast");
        assert!(highlight(&ui, 0, 3));
        viewport(&mut ui, "same\nold\nsame\nedited\nlast");
        assert!(!highlight(&ui, 0, 3));
        assert_eq!(text(&ui).as_deref(), Some("target"));
        ui.screens.clear();
        refresh(&mut ui);
        assert!(text(&ui).is_none());
        assert!(ui.selection_history.is_none());
    }

    #[test]
    fn wheel_with_button_held_starts_a_selection_without_a_drag_event() {
        let mut ui = Ui {
            view: View::Desk,
            ..Ui::default()
        };
        viewport(&mut ui, "one\ntwo\nthree");
        mouse(
            &mut ui,
            event(MouseEventKind::Down(MouseButton::Left), 0, 1),
        );
        wheel(&mut ui, "a", event(MouseEventKind::ScrollUp, 0, 1));
        viewport(&mut ui, "zero\none\ntwo");
        desk_release(&mut ui, event(MouseEventKind::Up(MouseButton::Left), 0, 1));
        assert_eq!(text(&ui).as_deref(), Some("one\nt"));
        assert!(ui.selection_copied && ui.attach_click.is_none());
    }

    #[test]
    fn drag_across_scrolled_pages_keeps_offscreen_rows_in_both_directions() {
        for view in [View::Desk, View::Focus] {
            for reverse in [false, true] {
                let mut ui = Ui {
                    view,
                    ..Ui::default()
                };
                let pages = [
                    "first\nsecond\nthird",
                    "second\nthird\nfourth",
                    "third\nfourth\nfifth",
                    "fourth\nfifth\nlast",
                ];
                let (y, x, end) = if reverse { (2, 2, 1) } else { (0, 1, 2) };
                let left = MouseButton::Left;
                viewport(&mut ui, pages[if reverse { 3 } else { 0 }]);
                mouse(&mut ui, event(MouseEventKind::Down(left), x, y));
                mouse(&mut ui, event(MouseEventKind::Drag(left), end, 2 - y));
                for i in 1..=3 {
                    viewport(&mut ui, pages[if reverse { 3 - i } else { i }]);
                }
                desk_release(&mut ui, event(MouseEventKind::Up(left), end, 2 - y));
                assert_eq!(
                    text(&ui).as_deref(),
                    Some("irst\nsecond\nthird\nfourth\nfifth\nlas")
                );
                assert!(ui.selection_copied);
            }
        }
    }

    #[test]
    fn desk_selection_preserves_soft_wraps_wide_and_combining_cells() {
        let mut ui = Ui {
            view: View::Desk,
            ..Ui::default()
        };
        viewport(&mut ui, "A界B e\u{301}🙂C\nlast");
        ui.screens = vec![(
            Rect::new(0, 0, 5, 3),
            "a".into(),
            vec![(0, 0), (0, 5), (1, 0)],
        )];
        let left = MouseButton::Left;
        mouse(&mut ui, event(MouseEventKind::Down(left), 2, 0));
        mouse(&mut ui, event(MouseEventKind::Drag(left), 2, 1));
        assert_eq!(text(&ui).as_deref(), Some("界B e\u{301}🙂"));
        assert!(highlight(&ui, 1, 0) && highlight(&ui, 2, 1));
        mouse(&mut ui, event(MouseEventKind::Drag(left), 1, 2));
        assert_eq!(text(&ui).as_deref(), Some("界B e\u{301}🙂C\nla"));
    }

    #[test]
    fn double_click_preserves_paths_and_wide_cells() {
        let mut parser = vt100::Parser::new(1, 48, 0);
        parser.process("a (src/界.rs), end".as_bytes());
        let screen = parser.screen();
        let (left, right) = token(screen, (0, 8)).unwrap();
        assert_eq!(copy_text(screen, (0, left), (0, right)), "src/界.rs");
        assert!(token(screen, (0, 1)).is_none());
    }

    #[test]
    fn selected_text_keeps_every_column_of_the_range() {
        let mut parser = vt100::Parser::new(2, 12, 0);
        parser.process(b"hello world\r\nsecond");
        let text = copy_text(parser.screen(), (0, 6), (1, 5));
        assert_eq!(text, "world\nsecond");
    }

    #[test]
    fn dragging_back_to_the_anchor_replaces_the_previous_range() {
        let mut ui = Ui::default();
        ui.previews
            .insert("a".into(), crate::model::Preview::new("abcdefghij", ""));
        ui.screens
            .push((Rect::new(2, 3, 10, 1), "a".into(), vec![(0, 0)]));
        mouse(
            &mut ui,
            event(MouseEventKind::Down(MouseButton::Left), 4, 3),
        );
        mouse(
            &mut ui,
            event(MouseEventKind::Drag(MouseButton::Left), 8, 3),
        );
        assert_eq!(text(&ui).as_deref(), Some("cdefg"));
        mouse(
            &mut ui,
            event(MouseEventKind::Drag(MouseButton::Left), 4, 3),
        );
        assert_eq!(text(&ui).as_deref(), Some("c"));
        let mut buffer = Buffer::empty(Rect::new(0, 0, 14, 5));
        paint(&mut buffer, &ui);
        assert!(buffer[(4, 3)].modifier.contains(Modifier::REVERSED));
        assert!(!buffer[(5, 3)].modifier.contains(Modifier::REVERSED));
        mouse(
            &mut ui,
            event(MouseEventKind::Drag(MouseButton::Left), 2, 3),
        );
        assert_eq!(text(&ui).as_deref(), Some("abc"));
    }

    #[test]
    fn copying_soft_wrapped_text_keeps_spaces_and_explicit_line_breaks() {
        let mut parser = vt100::Parser::new(5, 6, 0);
        parser.process(b"alpha beta\r\n\r\nlast");
        assert!(parser.screen().row_wrapped(0));
        assert!(!parser.screen().row_wrapped(1));
        for (anchor, head) in [((0, 0), (3, 3)), ((3, 3), (0, 0))] {
            assert_eq!(
                copy_text(parser.screen(), anchor, head),
                "alpha beta\n\nlast"
            );
        }
        assert_eq!(copy_text(parser.screen(), (0, 2), (1, 1)), "pha be");
    }

    #[test]
    fn copying_either_half_of_a_wide_character_keeps_the_whole_character() {
        let mut parser = vt100::Parser::new(2, 12, 0);
        parser.process("A界B🙂Ce\u{301}".as_bytes());
        assert!(parser.screen().cell(0, 2).unwrap().is_wide_continuation());
        assert!(parser.screen().cell(0, 5).unwrap().is_wide_continuation());
        for (anchor, head, expected) in [
            ((0, 2), (0, 5), "界B🙂"),
            ((0, 5), (0, 2), "界B🙂"),
            ((0, 2), (0, 2), "界"),
            ((0, 1), (0, 1), "界"),
            ((0, 7), (0, 7), "e\u{301}"),
        ] {
            assert_eq!(copy_text(parser.screen(), anchor, head), expected);
        }
    }

    #[test]
    fn painted_wide_character_selection_matches_the_copied_text() {
        let mut ui = Ui::default();
        ui.previews
            .insert("a".into(), crate::model::Preview::new("A界B🙂C", ""));
        ui.screens
            .push((Rect::new(0, 0, 12, 1), "a".into(), vec![(0, 0)]));
        ui.selection = Some(("a".into(), (0, 2), (0, 4)));
        assert_eq!(text(&ui).as_deref(), Some("界B🙂"));
        let mut buffer = Buffer::empty(Rect::new(0, 0, 12, 1));
        paint(&mut buffer, &ui);
        for column in 0..12 {
            assert_eq!(
                buffer[(column, 0)].modifier.contains(Modifier::REVERSED),
                (1..=5).contains(&column),
            );
        }
    }
}
