use editor_core::cells::{end_vcol, Cells};
use editor_core::wrap::WrapIndex;
use editor_core::{Document, EditorState};

use crate::canvas::Rect;
use crate::menu::{build_menus, build_tab_context_menu, MenuEntry, MenuState, TopMenu};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindButtonId {
    ToggleRegex,
    ToggleCase,
    ToggleWholeWord,
    ToggleWrap,
    ToggleInSelection,
    TogglePreserveCase,
    FindPrev,
    FindNext,
    FindAll,
    ReplaceOne,
    ReplaceAll,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusPillId {
    InputMode,
    Indent,
    LineEnding,
    Encoding,
    Syntax,
}

#[derive(Debug, Clone, Copy)]
pub struct VisualRow {
    pub doc_line: usize,
    pub start_col: usize, // char col within line
    pub end_col: usize,   // char col within line
    pub is_continuation: bool,
}

#[derive(Debug, Default)]
pub struct UiLayout {
    pub scale: f32,
    pub width: i32,
    pub line_height: f32,
    pub char_width: f32,

    pub menu_bar: Rect,
    pub menu_top_rects: Vec<(usize, Rect)>,
    pub menu_dropdown: Rect,
    pub menu_item_rects: Vec<(usize, Rect)>,
    pub submenu_dropdown: Rect,
    pub submenu_item_rects: Vec<(usize, Rect)>,
    pub menus: Vec<TopMenu>,

    pub tab_ctx_dropdown: Rect,
    pub tab_ctx_item_rects: Vec<(usize, Rect)>,
    pub tab_ctx_entries: Vec<MenuEntry>,

    pub tab_bar: Rect,
    pub tab_rects: Vec<(usize, Rect, Rect)>, // (tab_idx, full_rect, close_btn_rect)
    /// The part of the tab bar that shows tabs; they are scrolled when they don't all fit.
    pub tabs_view: Rect,
    pub new_tab_btn: Rect,

    pub gutter: Rect,
    pub editor: Rect,
    pub vscroll_track: Rect,
    pub vscroll_thumb: Rect,

    pub find_panel: Rect,
    pub find_input: Rect,
    pub replace_input: Rect,
    pub find_buttons: Vec<(FindButtonId, Rect)>,

    pub status_bar: Rect,
    pub status_pills: Vec<(StatusPillId, Rect)>,

    pub palette_box: Rect,
    pub palette_input: Rect,
    pub palette_items: Vec<(usize, Rect)>,

    pub confirm_box: Rect,
    pub confirm_buttons: [Rect; 3],

    pub total_visual_rows: usize,
    pub wrap_cols: usize,
}

/// Sizes of the tab bar for a number of tabs, in pixels.
struct TabMetrics {
    tab_w: i32,
    view_w: i32,
    max_scroll: i32,
}

fn tab_metrics(count: usize, width: i32, scale: f32) -> TabMetrics {
    let px = |logical: f32| (logical * scale).round() as i32;
    let count = count.max(1) as i32;
    let view_w = (width - px(32.0) - px(8.0)).max(px(95.0));
    let tab_w = (view_w / count).clamp(px(95.0), px(210.0));
    TabMetrics {
        tab_w,
        view_w,
        max_scroll: (tab_w * count - view_w).max(0),
    }
}

/// Scroll the tab bar by `delta` pixels, as far as there are tabs.
pub fn scroll_tabs(state: &mut EditorState, width: i32, scale: f32, delta: f32) {
    let max = tab_metrics(state.documents.len(), width, scale).max_scroll as f32;
    state.tab_scroll = (state.tab_scroll + delta).clamp(0.0, max);
}

/// Scroll the tab bar just far enough to show the whole active tab.
pub fn scroll_to_active_tab(state: &mut EditorState, width: i32, scale: f32) {
    let m = tab_metrics(state.documents.len(), width, scale);
    let left = (m.tab_w * state.active_tab as i32) as f32;
    let right_edge = left + (m.tab_w - m.view_w) as f32;
    state.tab_scroll = state
        .tab_scroll
        .min(left)
        .max(right_edge)
        .clamp(0.0, m.max_scroll as f32);
}

impl UiLayout {
    pub fn px(&self, logical: f32) -> i32 {
        (logical * self.scale).round() as i32
    }

    pub fn compute(
        state: &EditorState,
        menu_state: &MenuState,
        width: i32,
        height: i32,
        scale: f32,
        char_width: f32,
    ) -> Self {
        let mut l = Self {
            scale,
            width,
            char_width,
            line_height: (state.effective_font_size() * scale * state.settings.line_height)
                .round()
                .max(12.0),
            ..Default::default()
        };

        let menu_h = l.px(26.0);
        let tab_h = l.px(32.0);
        let status_h = l.px(26.0);
        let find_h = if state.find.visible {
            if state.find.show_replace {
                l.px(82.0)
            } else {
                l.px(44.0)
            }
        } else {
            0
        };

        l.menu_bar = Rect::new(0, 0, width, menu_h);
        l.menus = build_menus(state);
        let mut mx = l.px(4.0);
        for (idx, top) in l.menus.iter().enumerate() {
            let mw = ((top.label.len() as f32) * 7.6 * scale).round() as i32 + l.px(18.0);
            l.menu_top_rects.push((idx, Rect::new(mx, 0, mw, menu_h)));
            mx += mw;
        }

        // Open menu dropdown & cascading submenu geometry
        if let Some(open_idx) = menu_state.open_top {
            if let (Some(&(_, top_r)), Some(top_menu)) =
                (l.menu_top_rects.get(open_idx), l.menus.get(open_idx))
            {
                let drop_w = l.px(265.0);
                let row_h = l.px(26.0);
                let sep_h = l.px(9.0);
                let pad_y = l.px(4.0);
                let total_h: i32 = pad_y * 2
                    + top_menu
                        .items
                        .iter()
                        .map(|e| match e {
                            MenuEntry::Separator => sep_h,
                            _ => row_h,
                        })
                        .sum::<i32>();
                let dx = top_r.x.min((width - drop_w - l.px(4.0)).max(0));
                let dy = menu_h;
                l.menu_dropdown = Rect::new(dx, dy, drop_w, total_h);

                let mut iy = dy + pad_y;
                for (i, entry) in top_menu.items.iter().enumerate() {
                    let h = match entry {
                        MenuEntry::Separator => sep_h,
                        _ => row_h,
                    };
                    l.menu_item_rects
                        .push((i, Rect::new(dx + l.px(3.0), iy, drop_w - l.px(6.0), h)));
                    iy += h;
                }

                // Cascading submenu if open
                if let Some(sub_row_idx) = menu_state.open_submenu {
                    if let (Some(MenuEntry::Submenu { items, .. }), Some(&(_, parent_r))) = (
                        top_menu.items.get(sub_row_idx),
                        l.menu_item_rects.get(sub_row_idx),
                    ) {
                        let sub_w = l.px(265.0);
                        let sub_h: i32 = pad_y * 2
                            + items
                                .iter()
                                .map(|e| match e {
                                    MenuEntry::Separator => sep_h,
                                    _ => row_h,
                                })
                                .sum::<i32>();
                        let mut sx = l.menu_dropdown.right() - l.px(2.0);
                        if sx + sub_w > width - l.px(4.0) {
                            sx = (l.menu_dropdown.x - sub_w + l.px(2.0)).max(l.px(4.0));
                        }
                        let sy = (parent_r.y - pad_y).min((height - sub_h - l.px(4.0)).max(menu_h));
                        l.submenu_dropdown = Rect::new(sx, sy, sub_w, sub_h);

                        let mut siy = sy + pad_y;
                        for (si, entry) in items.iter().enumerate() {
                            let h = match entry {
                                MenuEntry::Separator => sep_h,
                                _ => row_h,
                            };
                            l.submenu_item_rects
                                .push((si, Rect::new(sx + l.px(3.0), siy, sub_w - l.px(6.0), h)));
                            siy += h;
                        }
                    }
                }
            }
        }

        l.tab_bar = Rect::new(0, menu_h, width, tab_h);
        l.status_bar = Rect::new(0, (height - status_h).max(menu_h + tab_h), width, status_h);
        l.find_panel = if find_h > 0 {
            Rect::new(
                0,
                (l.status_bar.y - find_h).max(menu_h + tab_h),
                width,
                find_h,
            )
        } else {
            Rect::default()
        };

        let body_top = menu_h + tab_h;
        let body_bottom = if find_h > 0 {
            l.find_panel.y
        } else {
            l.status_bar.y
        };
        let body_h = (body_bottom - body_top).max(0);

        let doc = state.active_doc();
        let eol_pill_w = if doc.mixed_line_endings { 66.0 } else { 46.0 };
        let gutter_w = if state.settings.show_line_numbers {
            let digits = doc.buffer.len_lines().max(1).to_string().len().max(3);
            ((digits as f32) * char_width).ceil() as i32 + l.px(24.0)
        } else {
            l.px(8.0)
        };
        let sb_w = l.px(12.0);

        l.gutter = Rect::new(0, body_top, gutter_w, body_h);
        l.vscroll_track = Rect::new((width - sb_w).max(gutter_w), body_top, sb_w, body_h);
        l.editor = Rect::new(
            gutter_w,
            body_top,
            (l.vscroll_track.x - gutter_w).max(0),
            body_h,
        );

        let text_pad_x = l.px(8.0);
        l.wrap_cols = (((l.editor.w - text_pad_x * 2).max(20)) as f32 / char_width.max(4.0))
            .floor()
            .max(10.0) as usize;

        // Compute tabs layout
        let new_btn_w = l.px(32.0);
        let TabMetrics {
            tab_w,
            view_w,
            max_scroll,
        } = tab_metrics(state.documents.len(), width, scale);
        let close_sz = l.px(18.0);

        let tabs_x = l.px(4.0);
        l.tabs_view = Rect::new(tabs_x, l.tab_bar.y, view_w, tab_h);
        let mut tx = tabs_x - (state.tab_scroll.round() as i32).clamp(0, max_scroll);
        for idx in 0..state.documents.len() {
            let r = Rect::new(
                tx,
                l.tab_bar.y + l.px(3.0),
                tab_w - l.px(2.0),
                tab_h - l.px(3.0),
            );
            let close_r = Rect::new(
                r.right() - close_sz - l.px(6.0),
                r.y + (r.h - close_sz) / 2,
                close_sz,
                close_sz,
            );
            l.tab_rects.push((idx, r, close_r));
            tx += tab_w;
        }
        l.new_tab_btn = Rect::new(
            tx.min(l.tabs_view.right()) + l.px(2.0),
            l.tab_bar.y + l.px(5.0),
            new_btn_w - l.px(4.0),
            tab_h - l.px(9.0),
        );

        // Compute Find/Replace panel layout
        if state.find.visible {
            let pad = l.px(8.0);
            let row_h = l.px(28.0);
            let row1_y = l.find_panel.y + pad;
            let row2_y = row1_y + row_h + l.px(8.0);

            let btn_w = l.px(32.0);
            let gap = l.px(4.0);
            let mut bx = pad;

            // Left toggle pills: Regex, Case, Whole Word, Wrap, In Sel
            let toggles_row1 = [
                (FindButtonId::ToggleRegex, l.px(32.0)),
                (FindButtonId::ToggleCase, l.px(32.0)),
                (FindButtonId::ToggleWholeWord, l.px(32.0)),
                (FindButtonId::ToggleWrap, l.px(46.0)),
                (FindButtonId::ToggleInSelection, l.px(48.0)),
            ];
            for (id, w) in toggles_row1 {
                l.find_buttons.push((id, Rect::new(bx, row1_y, w, row_h)));
                bx += w + gap;
            }

            let right_actions_w = l.px(52.0) + l.px(52.0) + l.px(68.0) + l.px(28.0) + gap * 4;
            let input_x = bx + l.px(4.0);
            let input_w = (width - input_x - right_actions_w - pad).max(l.px(120.0));
            l.find_input = Rect::new(input_x, row1_y, input_w, row_h);

            let mut rx = l.find_input.right() + gap + l.px(2.0);
            for (id, w) in [
                (FindButtonId::FindPrev, l.px(52.0)),
                (FindButtonId::FindNext, l.px(52.0)),
                (FindButtonId::FindAll, l.px(68.0)),
                (FindButtonId::Close, l.px(26.0)),
            ] {
                l.find_buttons.push((id, Rect::new(rx, row1_y, w, row_h)));
                rx += w + gap;
            }

            if state.find.show_replace {
                l.find_buttons.push((
                    FindButtonId::TogglePreserveCase,
                    Rect::new(pad, row2_y, l.px(110.0), row_h),
                ));
                l.replace_input = Rect::new(input_x, row2_y, input_w, row_h);
                let mut rx2 = l.replace_input.right() + gap + l.px(2.0);
                for (id, w) in [
                    (FindButtonId::ReplaceOne, l.px(74.0)),
                    (FindButtonId::ReplaceAll, l.px(94.0)),
                ] {
                    l.find_buttons.push((id, Rect::new(rx2, row2_y, w, row_h)));
                    rx2 += w + gap;
                }
            }
            let _ = btn_w;
        }

        // Compute Status bar clickable pills (right-aligned)
        let pill_h = status_h - l.px(4.0);
        let pill_y = l.status_bar.y + l.px(2.0);
        let mut sx = width - l.px(8.0);
        let pills = [
            (
                StatusPillId::Syntax,
                doc.syntax_name.len().max(6) as f32 * 7.5 + 20.0,
            ),
            (
                StatusPillId::Encoding,
                doc.encoding_label().chars().count().max(5) as f32 * 7.5 + 20.0,
            ),
            (StatusPillId::LineEnding, eol_pill_w),
            (StatusPillId::Indent, 84.0),
            (StatusPillId::InputMode, 42.0),
        ];
        for (id, logical_w) in pills {
            let pw = l.px(logical_w);
            sx -= pw;
            l.status_pills.push((id, Rect::new(sx, pill_y, pw, pill_h)));
            sx -= l.px(6.0);
        }

        // Right-click Tab Context Menu geometry
        if let Some((tab_idx, ax, ay)) = menu_state.tab_context {
            l.tab_ctx_entries = build_tab_context_menu(state, tab_idx);
            if !l.tab_ctx_entries.is_empty() {
                let drop_w = l.px(230.0);
                let row_h = l.px(26.0);
                let sep_h = l.px(9.0);
                let pad_y = l.px(4.0);
                let total_h: i32 = pad_y * 2
                    + l.tab_ctx_entries
                        .iter()
                        .map(|e| match e {
                            MenuEntry::Separator => sep_h,
                            _ => row_h,
                        })
                        .sum::<i32>();
                let dx = ax.clamp(l.px(4.0), (width - drop_w - l.px(4.0)).max(l.px(4.0)));
                let dy = ay.clamp(menu_h, (height - total_h - l.px(4.0)).max(menu_h));
                l.tab_ctx_dropdown = Rect::new(dx, dy, drop_w, total_h);

                let mut iy = dy + pad_y;
                for (i, entry) in l.tab_ctx_entries.iter().enumerate() {
                    let h = match entry {
                        MenuEntry::Separator => sep_h,
                        _ => row_h,
                    };
                    l.tab_ctx_item_rects
                        .push((i, Rect::new(dx + l.px(3.0), iy, drop_w - l.px(6.0), h)));
                    iy += h;
                }
            }
        }

        // Compute Command Palette overlay geometry
        if state.palette.visible {
            let pw = l.px(580.0).min(width - l.px(40.0)).max(l.px(260.0));
            let px = (width - pw) / 2;
            let py = body_top + l.px(14.0);
            let input_h = l.px(36.0);
            let item_h = l.px(30.0);
            let visible_items = state.palette.items.len().min(12);
            let total_h = input_h + l.px(12.0) + (visible_items as i32) * item_h + l.px(8.0);
            l.palette_box = Rect::new(px, py, pw, total_h);
            l.palette_input = Rect::new(
                px + l.px(8.0),
                py + l.px(8.0),
                pw - l.px(16.0),
                input_h - l.px(4.0),
            );
            let list_y = py + input_h + l.px(10.0);
            for i in 0..visible_items {
                let idx = state.palette.scroll + i;
                if idx < state.palette.items.len() {
                    l.palette_items.push((
                        idx,
                        Rect::new(
                            px + l.px(4.0),
                            list_y + (i as i32) * item_h,
                            pw - l.px(8.0),
                            item_h,
                        ),
                    ));
                }
            }
        }

        // Compute Unsaved Changes confirmation modal geometry
        if state.confirm_close.is_some() {
            let cw = l.px(450.0).min(width - l.px(32.0)).max(l.px(280.0));
            let ch = l.px(134.0);
            let cx = (width - cw) / 2;
            let cy = ((height - ch) / 2).max(menu_h + l.px(12.0));
            l.confirm_box = Rect::new(cx, cy, cw, ch);

            let btn_h = l.px(30.0);
            let by = cy + ch - btn_h - l.px(14.0);
            let gap = l.px(8.0);
            let w_cancel = l.px(82.0);
            let w_dont = l.px(104.0);
            let w_save = l.px(82.0);
            let right_edge = cx + cw - l.px(16.0);
            let r_cancel = Rect::new(right_edge - w_cancel, by, w_cancel, btn_h);
            let r_dont = Rect::new(r_cancel.x - gap - w_dont, by, w_dont, btn_h);
            let r_save = Rect::new(r_dont.x - gap - w_save, by, w_save, btn_h);
            l.confirm_buttons = [r_save, r_dont, r_cancel];
        }

        // Scrollbar thumb geometry
        l.total_visual_rows = count_visual_rows(doc, l.wrap_cols);
        let content_h = (l.total_visual_rows as f32) * l.line_height
            + if state.settings.scroll_past_end {
                (l.editor.h as f32) * 0.7
            } else {
                l.line_height
            };
        let view_h = (l.editor.h as f32).max(1.0);
        if content_h > view_h {
            let thumb_h = ((view_h / content_h) * (l.vscroll_track.h as f32))
                .clamp(l.px(24.0) as f32, l.vscroll_track.h as f32);
            let max_scroll = (content_h - view_h).max(1.0);
            let ratio = (doc.scroll_y / max_scroll).clamp(0.0, 1.0);
            let thumb_y = l.vscroll_track.y + (ratio * (l.vscroll_track.h as f32 - thumb_h)) as i32;
            l.vscroll_thumb = Rect::new(
                l.vscroll_track.x + l.px(2.0),
                thumb_y,
                (l.vscroll_track.w - l.px(4.0)).max(4),
                thumb_h as i32,
            );
        }

        l
    }

    pub fn visible_lines_count(&self) -> usize {
        ((self.editor.h as f32) / self.line_height.max(1.0)).ceil() as usize + 1
    }

    pub fn max_scroll_y(&self, state: &EditorState) -> f32 {
        let content_h = (self.total_visual_rows as f32) * self.line_height
            + if state.settings.scroll_past_end {
                (self.editor.h as f32) * 0.7
            } else {
                self.line_height
            };
        (content_h - (self.editor.h as f32)).max(0.0)
    }

    /// Map pixel coordinate `(px, py)` inside the editor area to `(doc_line, doc_col)` in char coords.
    pub fn pixel_to_line_col(&self, doc: &Document, px: f32, py: f32) -> (usize, usize) {
        let rel_y = (py - self.editor.y as f32 + doc.scroll_y).max(0.0);
        let visual_row_idx = (rel_y / self.line_height.max(1.0)).floor() as usize;
        let text_origin_x = self.editor.x as f32 + self.px(8.0) as f32;
        let rel_x = (px - text_origin_x + if doc.word_wrap { 0.0 } else { doc.scroll_x }).max(0.0);
        let visual_col = (rel_x / self.char_width.max(1.0)).round() as usize;

        if !doc.word_wrap {
            let line = visual_row_idx.min(doc.buffer.len_lines().saturating_sub(1));
            let col = visual_col_to_char_col(
                &doc.buffer.line_text_no_eol(line),
                visual_col,
                doc.tab_size,
            );
            (line, col)
        } else {
            let last_row = count_visual_rows(doc, self.wrap_cols).saturating_sub(1);
            let rows = build_visual_rows(doc, self.wrap_cols, visual_row_idx.min(last_row), 1);
            if let Some(vr) = rows.first() {
                let text = doc.buffer.line_slice_chars(
                    vr.doc_line,
                    vr.start_col,
                    vr.end_col - vr.start_col,
                );
                let col = visual_col_to_char_col(&text, visual_col, doc.tab_size);
                (vr.doc_line, vr.start_col + col)
            } else {
                (0, 0)
            }
        }
    }

    /// Width of the text of an unwrapped line.
    pub fn line_width_px(&self, doc: &Document, line: usize) -> f32 {
        end_vcol(&doc.buffer.line_text_no_eol(line), 0, doc.tab_size) as f32 * self.char_width
    }

    /// Ensure the primary cursor of the active document is visible inside the viewport.
    pub fn ensure_cursor_visible(&self, state: &mut EditorState) {
        let doc = state.active_doc_mut();
        let (line, col) = doc.buffer.char_to_line_col(doc.selections.primary().head);

        let cursor_row = if !doc.word_wrap {
            line
        } else {
            visual_row_of_line_col(doc, self.wrap_cols, line, col)
        };

        let cursor_y = (cursor_row as f32) * self.line_height;
        let view_h = (self.editor.h as f32).max(self.line_height);
        let margin_y = self.line_height * 2.0;

        if cursor_y < doc.scroll_y + margin_y {
            doc.scroll_y = (cursor_y - margin_y).max(0.0);
        } else if cursor_y + self.line_height > doc.scroll_y + view_h - margin_y {
            doc.scroll_y = (cursor_y + self.line_height - view_h + margin_y).max(0.0);
        }

        if !doc.word_wrap {
            let line_text = doc.buffer.line_slice_chars(line, 0, col);
            let visual_col = end_vcol(&line_text, 0, doc.tab_size);
            let cursor_x = (visual_col as f32) * self.char_width;
            let view_w = (self.editor.w - self.px(24.0)).max(20) as f32;
            let margin_x = self.char_width * 4.0;
            if cursor_x < doc.scroll_x + margin_x {
                doc.scroll_x = (cursor_x - margin_x).max(0.0);
            } else if cursor_x > doc.scroll_x + view_w - margin_x {
                doc.scroll_x = (cursor_x - view_w + margin_x).max(0.0);
            }
        } else {
            doc.scroll_x = 0.0;
        }
    }
}

/// Char column in `line` closest to screen column `target_vcol`.
pub fn visual_col_to_char_col(line: &str, target_vcol: usize, tab_size: usize) -> usize {
    let mut end = 0;
    for c in Cells::new(line, 0, tab_size) {
        if c.vcol + c.width / 2 >= target_vcol {
            return c.char_start;
        }
        end = c.char_start + c.char_len;
    }
    end
}

/// The wrap index of `doc`, up to date for `wrap_cols`.
fn wrap_index(doc: &Document, wrap_cols: usize) -> std::cell::Ref<'_, WrapIndex> {
    doc.wrap_index
        .borrow_mut()
        .update(doc.buffer.rope(), wrap_cols, doc.tab_size);
    doc.wrap_index.borrow()
}

pub fn count_visual_rows(doc: &Document, wrap_cols: usize) -> usize {
    if !doc.word_wrap || wrap_cols == 0 {
        return doc.buffer.len_lines().max(1);
    }
    wrap_index(doc, wrap_cols).total_rows()
}

pub fn visual_row_of_line_col(
    doc: &Document,
    wrap_cols: usize,
    target_line: usize,
    target_col: usize,
) -> usize {
    wrap_index(doc, wrap_cols).row_of(target_line, target_col)
}

/// Up to `count` wrapped rows starting at visual row `first_row`.
pub fn build_visual_rows(
    doc: &Document,
    wrap_cols: usize,
    first_row: usize,
    count: usize,
) -> Vec<VisualRow> {
    let index = wrap_index(doc, wrap_cols);
    if first_row >= index.total_rows() {
        return Vec::new();
    }
    let (mut line, mut segment) = index.line_at_row(first_row);
    let mut out = Vec::with_capacity(count);
    while out.len() < count && line < doc.buffer.len_lines() {
        let len = doc.buffer.line_len_chars_no_eol(line);
        let (start, end) = index.segment_cols(line, segment, len);
        out.push(VisualRow {
            doc_line: line,
            start_col: start,
            end_col: end,
            is_continuation: start > 0,
        });
        if end < len {
            segment += 1;
        } else {
            line += 1;
            segment = 0;
        }
    }
    out
}

/// `text` as it is drawn when it starts at screen column `vcol`: tabs become spaces, and characters
/// the text engine would treat as line breaks become blanks of the same byte length.
pub fn expand_tabs_for_display(text: &str, vcol: usize, tab_size: usize) -> String {
    let breaks_line = |c: char| {
        matches!(
            c,
            '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    };
    if !text.contains(|c| c == '\t' || breaks_line(c)) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 16);
    for cell in Cells::new(text, vcol, tab_size) {
        if cell.text == "\t" {
            out.extend(std::iter::repeat_n(' ', cell.width));
            continue;
        }
        for c in cell.text.chars() {
            match c.len_utf8() {
                _ if !breaks_line(c) => out.push(c),
                1 => out.push(' '),
                2 => out.push('\u{a0}'),
                _ => out.push('\u{2002}'),
            }
        }
    }
    out
}

#[cfg(test)]
mod wrap_tests {
    use super::*;
    use editor_core::EditorState;

    #[test]
    fn wrapped_tabs_and_wide_characters_stay_inside_the_window() {
        editor_core::test_support::isolate_config_dir();
        let mut state = EditorState::new_with_options(&[], false);
        let doc = state.active_doc_mut();
        doc.word_wrap = true;
        let text = "\tx".repeat(40) + &"\u{6f22}".repeat(50);
        doc.insert_text(&text, None);
        let mut col = 0;
        let rows = build_visual_rows(doc, 21, 0, 1000);
        for r in &rows {
            assert_eq!(r.start_col, col);
            col = r.end_col;
            let t = doc
                .buffer
                .line_slice_chars(0, r.start_col, r.end_col - r.start_col);
            assert!(end_vcol(&t, 0, doc.tab_size) <= 21);
        }
        assert_eq!(col, text.chars().count());
        assert_eq!(rows.len(), count_visual_rows(doc, 21));
        // Changing the tab size wraps again
        doc.tab_size = 2;
        assert!(count_visual_rows(doc, 21) < rows.len());
    }

    #[test]
    fn the_active_tab_and_new_tab_button_stay_visible() {
        editor_core::test_support::isolate_config_dir();
        let mut state = EditorState::new_with_options(&[], false);
        for _ in 0..30 {
            state.new_tab();
        }
        for active in [30, 0, 17] {
            state.select_tab(active);
            scroll_to_active_tab(&mut state, 1180, 1.0);
            let l = UiLayout::compute(&state, &MenuState::default(), 1180, 760, 1.0, 8.4);
            let tab = l.tab_rects[active].1;
            assert!(tab.x >= l.tabs_view.x && tab.right() <= l.tabs_view.right());
            assert!(l.new_tab_btn.x >= l.tabs_view.right() && l.new_tab_btn.right() <= 1180);
        }
    }

    /// The straightforward full scan that the cached index must agree with.
    fn expected_rows(doc: &Document, w: usize) -> Vec<(usize, usize, usize)> {
        let mut out = Vec::new();
        for l in 0..doc.buffer.len_lines() {
            let len = doc.buffer.line_len_chars_no_eol(l);
            let mut start = 0;
            loop {
                let end = (start + w).min(len);
                out.push((l, start, end));
                if end >= len {
                    break;
                }
                start = end;
            }
        }
        out
    }

    fn check(doc: &Document) {
        for w in [7, 10] {
            let want = expected_rows(doc, w);
            assert_eq!(count_visual_rows(doc, w), want.len());
            for first in 0..want.len() {
                let got: Vec<_> = build_visual_rows(doc, w, first, 3)
                    .iter()
                    .map(|r| (r.doc_line, r.start_col, r.end_col))
                    .collect();
                assert_eq!(got, want[first..(first + 3).min(want.len())]);
            }
            assert!(build_visual_rows(doc, w, want.len(), 3).is_empty());
        }
    }

    #[test]
    fn cached_wrap_rows_stay_correct_through_edits() {
        editor_core::test_support::isolate_config_dir();
        let mut state = EditorState::new_with_options(&[], false);
        state.active_doc_mut().word_wrap = true;
        check(state.active_doc());
        state
            .active_doc_mut()
            .insert_text("short\nzażółć gęślą jaźń, a much longer line\n\nend", None);
        check(state.active_doc());
        // Edit in the middle, joining and splitting lines
        state.active_doc_mut().go_to_line_col(2, Some(5));
        state
            .active_doc_mut()
            .insert_text("inserted\nlines\n", None);
        check(state.active_doc());
        assert!(state.active_doc_mut().undo());
        check(state.active_doc());
        assert!(state.active_doc_mut().redo());
        check(state.active_doc());
    }
}
