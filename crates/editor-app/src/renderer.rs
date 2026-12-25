use editor_core::cells::{end_vcol, Cells};
use editor_core::wrap::is_even;
use editor_core::{EditorState, FindFocus, HighlightSpan, MiniInput, PaletteMode, Rgba};

use crate::canvas::{Canvas, Rect, TextEngine};
use crate::layout::{
    build_visual_rows, expand_tabs_for_display, visual_col_to_char_col, FindButtonId, StatusPillId,
    UiLayout, VisualRow,
};
use crate::menu::{MenuEntry, MenuState};

pub fn render_frame(
    canvas: &mut Canvas<'_>,
    text_engine: &mut TextEngine,
    state: &mut EditorState,
    menu_state: &MenuState,
    layout: &UiLayout,
    caret_visible: bool,
    find_focused: bool,
    mouse_pos: (f32, f32),
) {
    let theme = state.theme.clone();
    canvas.clear(theme.editor_bg);
    // Carets are placed (and recorded) whenever they could show; `caret_on` decides the phase
    canvas.caret_on = caret_visible;
    canvas.blink_marks.clear();
    canvas.ime_spot = None;

    render_menu_bar(canvas, text_engine, state, menu_state, layout, mouse_pos);
    render_tab_bar(canvas, text_engine, state, layout, mouse_pos);
    render_editor_viewport(
        canvas,
        text_engine,
        state,
        layout,
        !find_focused && !menu_state.has_any_popup() && state.confirm_close.is_none(),
    );
    if state.find.visible {
        render_find_panel(
            canvas,
            text_engine,
            state,
            layout,
            find_focused && !menu_state.has_any_popup() && state.confirm_close.is_none(),
            mouse_pos,
        );
    }
    render_status_bar(canvas, text_engine, state, layout, mouse_pos);
    if state.palette.visible {
        render_palette(canvas, text_engine, state, layout, true, mouse_pos);
    }
    if menu_state.is_open() {
        render_menu_dropdowns(canvas, text_engine, state, menu_state, layout);
    }
    if menu_state.tab_context.is_some() {
        render_menu_popup(
            canvas,
            text_engine,
            state,
            layout,
            layout.tab_ctx_dropdown,
            &layout.tab_ctx_entries,
            &layout.tab_ctx_item_rects,
            None,
            menu_state.selected,
        );
    }
    if state.confirm_close.is_some() {
        render_confirm_close_modal(canvas, text_engine, state, layout, mouse_pos);
    }
}

fn render_menu_bar(
    canvas: &mut Canvas<'_>,
    text_engine: &mut TextEngine,
    state: &EditorState,
    menu_state: &MenuState,
    layout: &UiLayout,
    mouse_pos: (f32, f32),
) {
    let t = &state.theme;
    canvas.fill_rect(layout.menu_bar, t.menu_bar_bg);
    canvas.fill_rect(
        Rect::new(0, layout.menu_bar.bottom() - 1, layout.width, 1),
        t.panel_border,
    );

    let font_px = 12.5 * layout.scale;
    for &(idx, rect) in &layout.menu_top_rects {
        let Some(top) = layout.menus.get(idx) else {
            continue;
        };
        let is_open = menu_state.open_top == Some(idx);
        let is_hover = rect.contains(mouse_pos.0, mouse_pos.1);
        if is_open || is_hover {
            canvas.fill_rect(rect, t.menu_hover_bg);
        }
        let ty = rect.y + (rect.h - layout.px(16.0)) / 2;
        text_engine.draw_ui_text(
            canvas,
            rect.x + layout.px(9.0),
            ty,
            top.label,
            t.menu_fg,
            font_px,
            false,
            false,
        );
    }
}

fn render_menu_dropdowns(
    canvas: &mut Canvas<'_>,
    text_engine: &mut TextEngine,
    state: &EditorState,
    menu_state: &MenuState,
    layout: &UiLayout,
) {
    let Some(open_idx) = menu_state.open_top else {
        return;
    };
    let Some(top) = layout.menus.get(open_idx) else {
        return;
    };
    render_menu_popup(
        canvas,
        text_engine,
        state,
        layout,
        layout.menu_dropdown,
        &top.items,
        &layout.menu_item_rects,
        menu_state.open_submenu,
        menu_state.selected,
    );

    if let Some(sub_idx) = menu_state.open_submenu {
        if let Some(MenuEntry::Submenu { items, .. }) = top.items.get(sub_idx) {
            render_menu_popup(
                canvas,
                text_engine,
                state,
                layout,
                layout.submenu_dropdown,
                items,
                &layout.submenu_item_rects,
                None,
                menu_state.sub_selected,
            );
        }
    }
}

fn render_menu_popup(
    canvas: &mut Canvas<'_>,
    text_engine: &mut TextEngine,
    state: &EditorState,
    layout: &UiLayout,
    box_rect: Rect,
    entries: &[MenuEntry],
    item_rects: &[(usize, Rect)],
    active_sub_idx: Option<usize>,
    selected: Option<usize>,
) {
    if box_rect.w <= 0 || box_rect.h <= 0 {
        return;
    }
    let t = &state.theme;
    // Soft drop shadow
    let shadow = Rect::new(
        box_rect.x + layout.px(3.0),
        box_rect.y + layout.px(4.0),
        box_rect.w,
        box_rect.h,
    );
    canvas.fill_rect(shadow, Rgba::rgba(0, 0, 0, 100));
    canvas.fill_rect(box_rect, t.menu_bg);
    canvas.stroke_rect(box_rect, 1, t.panel_border);

    let font_px = 12.5 * layout.scale;
    for &(idx, rect) in item_rects {
        let Some(entry) = entries.get(idx) else {
            continue;
        };
        match entry {
            MenuEntry::Separator => {
                let sy = rect.y + rect.h / 2;
                canvas.fill_rect(
                    Rect::new(rect.x + layout.px(6.0), sy, rect.w - layout.px(12.0), 1),
                    t.menu_separator,
                );
            }
            MenuEntry::Action {
                label,
                shortcut,
                checked,
                ..
            } => {
                if selected == Some(idx) {
                    canvas.fill_rect(rect, t.menu_hover_bg);
                }
                let ty = rect.y + (rect.h - layout.px(16.0)) / 2;
                canvas.with_clip(rect, |c| {
                    if *checked {
                        text_engine.draw_ui_text(
                            c,
                            rect.x + layout.px(6.0),
                            ty,
                            "✓",
                            t.tab_accent,
                            font_px,
                            false,
                            true,
                        );
                    }
                    text_engine.draw_ui_text(
                        c,
                        rect.x + layout.px(24.0),
                        ty,
                        label,
                        t.menu_fg,
                        font_px,
                        false,
                        false,
                    );
                    if let Some(ref sc) = shortcut {
                        let sw = (sc.len() as f32 * 7.0 * layout.scale) as i32 + layout.px(10.0);
                        text_engine.draw_ui_text(
                            c,
                            rect.right() - sw,
                            ty + layout.px(1.0),
                            sc,
                            t.menu_muted_fg,
                            font_px * 0.88,
                            false,
                            false,
                        );
                    }
                });
            }
            MenuEntry::Submenu { label, .. } => {
                let active = active_sub_idx == Some(idx) || selected == Some(idx);
                if active {
                    canvas.fill_rect(rect, t.menu_hover_bg);
                }
                let ty = rect.y + (rect.h - layout.px(16.0)) / 2;
                canvas.with_clip(rect, |c| {
                    text_engine.draw_ui_text(
                        c,
                        rect.x + layout.px(24.0),
                        ty,
                        label,
                        t.menu_fg,
                        font_px,
                        false,
                        false,
                    );
                    text_engine.draw_ui_text(
                        c,
                        rect.right() - layout.px(16.0),
                        ty,
                        "▸",
                        t.menu_muted_fg,
                        font_px,
                        false,
                        false,
                    );
                });
            }
        }
    }
}

fn render_tab_bar(
    canvas: &mut Canvas<'_>,
    text_engine: &mut TextEngine,
    state: &EditorState,
    layout: &UiLayout,
    mouse_pos: (f32, f32),
) {
    let t = &state.theme;
    canvas.fill_rect(layout.tab_bar, t.tab_bar_bg);
    canvas.fill_rect(
        Rect::new(0, layout.tab_bar.bottom() - 1, layout.width, 1),
        t.panel_border,
    );

    let ui_font = 12.5 * layout.scale;
    canvas.with_clip(layout.tabs_view, |canvas| {
        for &(idx, tab_r, close_r) in &layout.tab_rects {
            if tab_r.right() <= layout.tabs_view.x || tab_r.x >= layout.tabs_view.right() {
                continue;
            }
            let Some(doc) = state.documents.get(idx) else {
                continue;
            };
            let is_active = idx == state.active_tab;
            let is_hover = tab_r.contains(mouse_pos.0, mouse_pos.1)
                && layout.tabs_view.contains(mouse_pos.0, mouse_pos.1);
            let bg = if is_active {
                t.tab_active_bg
            } else if is_hover {
                t.tab_hover_bg
            } else {
                t.tab_inactive_bg
            };
            canvas.fill_rect(tab_r, bg);

            if is_active {
                canvas.fill_rect(
                    Rect::new(tab_r.x, tab_r.y, tab_r.w, layout.px(2.0)),
                    t.tab_accent,
                );
            }

            let fg = if is_active {
                t.tab_fg
            } else {
                t.tab_inactive_fg
            };
            let title = doc.display_title();
            let text_clip = Rect::new(
                tab_r.x + layout.px(8.0),
                tab_r.y,
                (close_r.x - tab_r.x - layout.px(12.0)).max(0),
                tab_r.h,
            );
            canvas.with_clip(text_clip, |c| {
                let ty = tab_r.y + (tab_r.h - layout.px(16.0)) / 2;
                text_engine.draw_ui_text(c, text_clip.x, ty, &title, fg, ui_font, false, is_active);
            });

            let close_hover = close_r.contains(mouse_pos.0, mouse_pos.1);
            if doc.pinned {
                if doc.is_dirty() {
                    canvas.fill_circle(
                        close_r.x + close_r.w / 2,
                        close_r.y + close_r.h / 2,
                        layout.px(4.0).max(3),
                        t.tab_dirty_dot,
                    );
                } else {
                    // Pinned badge indicator instead of close '×' so pinned tabs aren't closed by accident
                    let pin_sz = layout.px(5.0).max(4);
                    let px = close_r.x + (close_r.w - pin_sz) / 2;
                    let py = close_r.y + (close_r.h - pin_sz) / 2;
                    canvas.fill_rect(Rect::new(px, py, pin_sz, pin_sz), t.tab_accent);
                }
            } else if doc.is_dirty() && !close_hover {
                canvas.fill_circle(
                    close_r.x + close_r.w / 2,
                    close_r.y + close_r.h / 2,
                    layout.px(4.0).max(3),
                    t.tab_dirty_dot,
                );
            } else if is_active || is_hover || close_hover {
                if close_hover {
                    canvas.fill_rect(close_r, t.button_bg);
                }
                let cx = close_r.x + layout.px(4.0);
                let cy = close_r.y + layout.px(1.0);
                text_engine.draw_ui_text(canvas, cx, cy, "×", fg, ui_font, false, false);
            }
        }
    });

    // '+' New Tab button
    let plus_hover = layout.new_tab_btn.contains(mouse_pos.0, mouse_pos.1);
    if plus_hover {
        canvas.fill_rect(layout.new_tab_btn, t.tab_hover_bg);
    }
    text_engine.draw_ui_text(
        canvas,
        layout.new_tab_btn.x + layout.px(8.0),
        layout.new_tab_btn.y + layout.px(3.0),
        "+",
        t.tab_inactive_fg,
        14.0 * layout.scale,
        false,
        true,
    );
}

fn render_editor_viewport(
    canvas: &mut Canvas<'_>,
    text_engine: &mut TextEngine,
    state: &mut EditorState,
    layout: &UiLayout,
    caret_visible: bool,
) {
    state.refresh_find_matches();
    let theme = state.theme.clone();
    let settings = state.settings.clone();
    let font_size_px = state.effective_font_size() * layout.scale;
    let find_matches = if state.find.visible {
        state.find.matches.clone()
    } else {
        Default::default()
    };
    let find_active = state.find.current_match;

    // Draw gutter background + border
    canvas.fill_rect(layout.gutter, theme.gutter_bg);
    canvas.fill_rect(
        Rect::new(
            layout.gutter.right() - 1,
            layout.gutter.y,
            1,
            layout.gutter.h,
        ),
        theme.panel_border,
    );
    canvas.fill_rect(layout.editor, theme.editor_bg);

    let first_vrow = (state.active_doc().scroll_y / layout.line_height.max(1.0)).floor() as usize;
    let visible_count = layout.visible_lines_count() + 1;
    let y_offset = -(state.active_doc().scroll_y % layout.line_height.max(1.0));
    let text_pad_x = layout.px(8.0);
    let text_origin_x = layout.editor.x + text_pad_x;

    let (primary_line, _) = {
        let d = state.active_doc();
        d.buffer.char_to_line_col(d.selections.primary().head)
    };
    let bracket_pair = if settings.highlight_matching_brackets {
        let d = state.active_doc();
        d.buffer.find_matching_bracket(d.selections.primary().head)
    } else {
        None
    };
    let smart_matches = if settings.smart_highlighting {
        state.smart_highlights()
    } else {
        Default::default()
    };

    let rows: Vec<VisualRow> = {
        let doc = state.active_doc();
        if !doc.word_wrap {
            let total = doc.buffer.len_lines();
            let end = (first_vrow + visible_count).min(total);
            (first_vrow..end)
                .map(|l| VisualRow {
                    doc_line: l,
                    start_col: 0,
                    end_col: doc.buffer.line_len_chars_no_eol(l),
                    is_continuation: false,
                })
                .collect()
        } else {
            build_visual_rows(doc, layout.wrap_cols, first_vrow, visible_count)
        }
    };

    let scroll_x = if state.active_doc().word_wrap {
        0.0
    } else {
        state.active_doc().scroll_x
    };
    let tab_size = state.active_doc().tab_size;
    let selections = state.active_doc().selections.clone();
    let is_large_file = state.active_doc().is_large_file;

    // Horizontal windowing for ultra-long single lines (e.g. minified 5MB JSON)
    let horiz_start_col = if scroll_x > 0.0 {
        ((scroll_x / layout.char_width.max(1.0)).floor() as usize).saturating_sub(8)
    } else {
        0
    };
    let max_visible_cols =
        (((layout.editor.w as f32) / layout.char_width.max(1.0)).ceil() as usize) + 32;

    for (vi, row) in rows.iter().enumerate() {
        let row_y = layout.editor.y + (y_offset + (vi as f32) * layout.line_height).round() as i32;
        let row_h = layout.line_height.ceil() as i32;
        let doc_line = row.doc_line;

        // 1. Current line highlight
        if settings.highlight_current_line && doc_line == primary_line {
            canvas.with_clip(layout.editor, |c| {
                c.fill_rect(
                    Rect::new(layout.editor.x, row_y, layout.editor.w, row_h),
                    theme.current_line_bg,
                );
            });
        }

        // 2. Line number in gutter
        if settings.show_line_numbers && !row.is_continuation {
            let num_str = (doc_line + 1).to_string();
            let fg = if doc_line == primary_line {
                theme.gutter_active_fg
            } else {
                theme.gutter_fg
            };
            let nx = layout.gutter.right()
                - layout.px(10.0)
                - ((num_str.len() as f32) * layout.char_width).round() as i32;
            canvas.with_clip(layout.gutter, |c| {
                text_engine.draw_ui_text(
                    c,
                    nx,
                    row_y + layout.px(1.0),
                    &num_str,
                    fg,
                    font_size_px * 0.92,
                    true,
                    false,
                );
            });
        }

        let line_start_char = state.active_doc().buffer.line_start_char(doc_line);
        let row_start_char = line_start_char + row.start_col;
        let row_end_char = line_start_char + row.end_col;

        // Slice only the visible segment of this row (protects against multi-MB single lines!)
        // `slice_start_vcol` is the screen column within the row where the slice starts
        let (slice_start_col, slice_start_vcol, slice_end_col) = if state.active_doc().word_wrap {
            (row.start_col, 0, row.end_col)
        } else {
            let line_len = row.end_col;
            if line_len > 2048 {
                let buf = &state.active_doc().buffer;
                let line = buf
                    .rope()
                    .slice(buf.line_start_char(doc_line)..buf.line_start_char(doc_line) + line_len);
                let (s, vcol) = if horiz_start_col == 0 || is_even(line) {
                    let s = horiz_start_col.min(line_len);
                    (s, s)
                } else {
                    let text = line.to_string();
                    let s = visual_col_to_char_col(&text, horiz_start_col, tab_size);
                    let end = text.char_indices().nth(s).map_or(text.len(), |(b, _)| b);
                    (s, end_vcol(&text[..end], 0, tab_size))
                };
                (s, vcol, (s + max_visible_cols).min(line_len))
            } else {
                (0, 0, line_len)
            }
        };
        let raw_slice = state.active_doc().buffer.line_slice_chars(
            doc_line,
            slice_start_col,
            slice_end_col.saturating_sub(slice_start_col),
        );
        let display_text = expand_tabs_for_display(&raw_slice, slice_start_vcol, tab_size);

        // Compute visual x helper for any char col within this row
        let col_to_x = |char_col: usize| -> i32 {
            let clamped = char_col.clamp(slice_start_col, slice_end_col);
            let rel = clamped.saturating_sub(slice_start_col);
            let prefix: String = raw_slice.chars().take(rel).collect();
            let vcol = end_vcol(&prefix, slice_start_vcol, tab_size);
            text_origin_x + ((vcol as f32) * layout.char_width - scroll_x).round() as i32
        };

        // 3. Draw background overlays (Smart highlights, Find matches, Bracket match, Selections)
        canvas.with_clip(layout.editor, |c| {
            // Smart highlighting
            for m in smart_matches.iter() {
                if m.end <= row_start_char || m.start >= row_end_char {
                    continue;
                }
                let s_col = m.start.max(row_start_char) - line_start_char;
                let e_col = m.end.min(row_end_char) - line_start_char;
                let x1 = col_to_x(s_col);
                let x2 = col_to_x(e_col);
                if x2 > x1 {
                    c.fill_rect(
                        Rect::new(x1, row_y, x2 - x1, row_h),
                        theme.smart_highlight_bg,
                    );
                }
            }

            // Find matches
            for (mi, m) in find_matches.iter().enumerate() {
                if m.end <= row_start_char || m.start >= row_end_char {
                    continue;
                }
                let s_col = m.start.max(row_start_char) - line_start_char;
                let e_col = m.end.min(row_end_char) - line_start_char;
                let x1 = col_to_x(s_col);
                let x2 = col_to_x(e_col);
                if x2 > x1 {
                    let bg = if find_active == Some(mi) {
                        theme.find_active_bg
                    } else {
                        theme.find_match_bg
                    };
                    c.fill_rect(Rect::new(x1, row_y, x2 - x1, row_h), bg);
                }
            }

            // Matching brackets
            if let Some((b1, b2)) = bracket_pair {
                for b in [b1, b2] {
                    if b >= row_start_char && b < row_end_char {
                        let col = b - line_start_char;
                        let x1 = col_to_x(col);
                        let w = layout.char_width.ceil() as i32;
                        c.fill_rect(Rect::new(x1, row_y, w, row_h), theme.bracket_match_bg);
                    }
                }
            }

            // Multi-selections
            for sel in selections.selections() {
                if sel.is_empty() {
                    continue;
                }
                let s = sel.start();
                let e = sel.end();
                if e < row_start_char || s > row_end_char {
                    continue;
                }
                let s_col = s.max(row_start_char) - line_start_char;
                let e_col = e.min(row_end_char) - line_start_char;
                let x1 = col_to_x(s_col);
                let mut x2 = col_to_x(e_col);
                // Show newline selection sliver if selection extends past this line
                if e > row_end_char && !row.is_continuation {
                    x2 += (layout.char_width * 0.65).round() as i32;
                }
                if x2 > x1 {
                    c.fill_rect(Rect::new(x1, row_y, x2 - x1, row_h), theme.selection_bg);
                }
            }

            // 4. Draw text (skip syntax engine completely when in Plain Text or Large File mode)
            let draw_x = text_origin_x
                + ((slice_start_vcol as f32) * layout.char_width - scroll_x).round() as i32;

            let is_plain = is_large_file || state.active_doc().syntax_name == "Plain Text";
            let spans: Vec<HighlightSpan> = if is_plain {
                Vec::new()
            } else if slice_start_col == 0
                && !raw_slice.contains('\t')
                && !state.active_doc().word_wrap
            {
                let doc = &mut state.documents[state.active_tab];
                let mgr = &state.syntax_mgr;
                let buf_ref = &doc.buffer;
                doc.syntax_cache
                    .highlight_line(
                        doc_line,
                        |l| {
                            let mut s = buf_ref.line_text_no_eol(l);
                            s.push('\n');
                            s
                        },
                        mgr,
                        theme.editor_fg,
                    )
                    .to_vec()
            } else if !is_large_file && slice_start_col == 0 && raw_slice.len() < 4096 {
                // Adjust byte spans when tabs are expanded or wrapped
                let doc = &mut state.documents[state.active_tab];
                let mgr = &state.syntax_mgr;
                let buf_ref = &doc.buffer;
                let line_spans = doc
                    .syntax_cache
                    .highlight_line(
                        doc_line,
                        |l| {
                            let mut s = buf_ref.line_text_no_eol(l);
                            s.push('\n');
                            s
                        },
                        mgr,
                        theme.editor_fg,
                    )
                    .to_vec();
                remap_spans_for_slice(
                    &buf_ref.line_text_no_eol(doc_line),
                    &line_spans,
                    row.start_col,
                    row.end_col,
                    tab_size,
                )
            } else {
                Vec::new()
            };

            text_engine.draw_code_line(
                c,
                draw_x,
                row_y,
                &display_text,
                &spans,
                theme.editor_fg,
                &settings.font_family,
                font_size_px,
                layout.line_height,
            );

            // 5. Whitespace markers
            if settings.show_whitespace {
                for cell in Cells::new(&raw_slice, slice_start_vcol, tab_size) {
                    let step = cell.width;
                    if cell.text == " " || cell.text == "\t" {
                        let vcol = cell.vcol - slice_start_vcol;
                        let wx = draw_x + ((vcol as f32) * layout.char_width).round() as i32;
                        let mid_y = row_y + row_h / 2;
                        if cell.text == " " {
                            let dot = layout.px(2.0).max(2);
                            c.fill_rect(
                                Rect::new(
                                    wx + (layout.char_width * 0.45) as i32,
                                    mid_y - dot / 2,
                                    dot,
                                    dot,
                                ),
                                theme.whitespace_fg,
                            );
                        } else {
                            let aw = ((step as f32) * layout.char_width - layout.px(4.0) as f32)
                                .max(4.0) as i32;
                            c.fill_rect(
                                Rect::new(wx + layout.px(2.0), mid_y, aw, 1),
                                theme.whitespace_fg,
                            );
                        }
                    }
                }
            }

            // 6. Multi-cursor carets
            if caret_visible && !state.palette.visible {
                let primary = selections.primary();
                for sel in selections.selections() {
                    let h = sel.head;
                    let on_row = if row.is_continuation {
                        h > row_start_char && h <= row_end_char
                    } else {
                        h >= row_start_char && h <= row_end_char
                    };
                    if on_row {
                        let col = h - line_start_char;
                        let cx = col_to_x(col);
                        if *sel == primary {
                            c.ime_spot =
                                Some(Rect::new(cx, row_y, layout.char_width as i32, row_h));
                        }
                        if state.overwrite_mode {
                            let next_char = if h < row_end_char {
                                state
                                    .active_doc()
                                    .buffer
                                    .next_grapheme_boundary(h)
                                    .min(row_end_char)
                            } else {
                                h
                            };
                            let min_cell_w = layout.char_width.round().max(6.0) as i32;
                            let cell_w = if next_char > h {
                                (col_to_x(next_char - line_start_char) - cx).max(min_cell_w)
                            } else {
                                min_cell_w
                            };
                            let fill_alpha = if theme.is_dark { 85 } else { 65 };
                            let block_col =
                                Rgba::rgba(theme.caret.r, theme.caret.g, theme.caret.b, fill_alpha);
                            c.caret_rect(Rect::new(cx, row_y + 1, cell_w, row_h - 2), block_col);
                            let bar_h = layout.px(2.0).max(2);
                            c.caret_rect(
                                Rect::new(
                                    cx,
                                    (row_y + row_h - 1 - bar_h).max(row_y + 1),
                                    cell_w,
                                    bar_h,
                                ),
                                theme.caret,
                            );
                        } else {
                            let cw = layout.px(2.0).max(2);
                            c.caret_rect(Rect::new(cx, row_y + 1, cw, row_h - 2), theme.caret);
                        }
                    }
                }
            }
        });
    }

    // 7. Vertical scrollbar + Whole-file Match & Cursor Ticks
    canvas.fill_rect(layout.vscroll_track, theme.scrollbar_track);
    if layout.vscroll_thumb.h > 0 {
        canvas.fill_rect(layout.vscroll_thumb, theme.scrollbar_thumb);
    }

    let track = layout.vscroll_track;
    if track.h > 4 && track.w > 2 {
        let total_lines = state.active_doc().buffer.len_lines().max(1) as f32;
        let tick_h = layout.px(2.0).max(2);
        let pad = layout.px(1.0).max(1);
        let tick_x = track.x + pad;
        let tick_w = (track.w - pad * 2).max(2);

        let line_to_tick_y = |line_idx: usize| -> i32 {
            let ratio = ((line_idx as f32 + 0.5) / total_lines).clamp(0.0, 1.0);
            (track.y + (ratio * (track.h - tick_h) as f32).round() as i32)
                .clamp(track.y, track.bottom() - tick_h)
        };

        // Smart Highlight ticks
        if !smart_matches.is_empty() {
            let smart_col = if theme.is_dark {
                Rgba::rgba(0x5F, 0xB3, 0xB3, 185)
            } else {
                Rgba::rgba(0x09, 0x69, 0xDA, 165)
            };
            let stride = (smart_matches.len() / 250).max(1);
            let buf = &state.active_doc().buffer;
            for m in smart_matches.iter().step_by(stride) {
                let (line, _) = buf.char_to_line_col(m.start);
                let ty = line_to_tick_y(line);
                canvas.fill_rect(Rect::new(tick_x, ty, tick_w, tick_h), smart_col);
            }
        }

        // Find Match ticks (amber for matches, bright thicker bar for active match)
        if !find_matches.is_empty() {
            let match_col = Rgba::rgba(0xF9, 0xAE, 0x58, 215);
            let active_col = Rgba::rgb(0xFF, 0xD1, 0x66);
            let stride = (find_matches.len() / 350).max(1);
            let buf = &state.active_doc().buffer;
            for (mi, m) in find_matches.iter().enumerate().step_by(stride) {
                if Some(mi) == find_active {
                    continue;
                }
                let (line, _) = buf.char_to_line_col(m.start);
                let ty = line_to_tick_y(line);
                canvas.fill_rect(Rect::new(tick_x, ty, tick_w, tick_h), match_col);
            }
            if let Some(active_idx) = find_active {
                if let Some(m) = find_matches.get(active_idx) {
                    let (line, _) = buf.char_to_line_col(m.start);
                    let ty = line_to_tick_y(line);
                    canvas.fill_rect(
                        Rect::new(track.x, ty, track.w, (tick_h + 1).min(track.h)),
                        active_col,
                    );
                }
            }
        }

        // Active Cursor(s) ticks
        {
            let buf = &state.active_doc().buffer;
            let stride = (selections.len() / 200).max(1);
            for sel in selections.selections().iter().step_by(stride) {
                let (line, _) = buf.char_to_line_col(sel.head);
                let ty = line_to_tick_y(line);
                canvas.fill_rect(Rect::new(track.x, ty, track.w, tick_h), theme.caret);
            }
        }
    }
}

fn remap_spans_for_slice(
    full_line: &str,
    spans: &[HighlightSpan],
    start_col: usize,
    end_col: usize,
    tab_size: usize,
) -> Vec<HighlightSpan> {
    if spans.is_empty() {
        return Vec::new();
    }
    // Map each original byte offset in [start_col..end_col] to display byte offset
    let chars: Vec<(usize, char)> = full_line.char_indices().collect();
    let s_idx = start_col.min(chars.len());
    let e_idx = end_col.min(chars.len());
    if s_idx >= e_idx {
        return Vec::new();
    }
    let slice_start_byte = chars[s_idx].0;
    let slice_end_byte = if e_idx < chars.len() {
        chars[e_idx].0
    } else {
        full_line.len()
    };

    // Fast path if no tabs and starts at 0
    if s_idx == 0 && !full_line[..slice_end_byte].contains('\t') {
        return spans
            .iter()
            .filter_map(|sp| {
                let s = sp.start_byte.min(slice_end_byte);
                let e = sp.end_byte.min(slice_end_byte);
                if s < e {
                    Some(HighlightSpan {
                        start_byte: s,
                        end_byte: e,
                        fg: sp.fg,
                        bold: sp.bold,
                        italic: sp.italic,
                    })
                } else {
                    None
                }
            })
            .collect();
    }

    // Build byte map for slice
    let mut orig_to_disp = Vec::with_capacity(e_idx - s_idx + 1);
    let mut orig_byte = slice_start_byte;
    let mut disp_byte = 0usize;
    for cell in Cells::new(&full_line[slice_start_byte..slice_end_byte], 0, tab_size) {
        orig_to_disp.push((orig_byte, disp_byte));
        orig_byte += cell.text.len();
        disp_byte += if cell.text == "\t" {
            cell.width
        } else {
            cell.text.len()
        };
    }
    orig_to_disp.push((slice_end_byte, disp_byte));

    let map_byte = |b: usize| -> usize {
        match orig_to_disp.binary_search_by_key(&b, |&(ob, _)| ob) {
            Ok(i) => orig_to_disp[i].1,
            Err(i) => {
                if i == 0 {
                    0
                } else if i >= orig_to_disp.len() {
                    disp_byte
                } else {
                    orig_to_disp[i - 1].1
                }
            }
        }
    };

    spans
        .iter()
        .filter_map(|sp| {
            if sp.end_byte <= slice_start_byte || sp.start_byte >= slice_end_byte {
                return None;
            }
            let ns = map_byte(sp.start_byte.max(slice_start_byte));
            let ne = map_byte(sp.end_byte.min(slice_end_byte));
            if ns < ne {
                Some(HighlightSpan {
                    start_byte: ns,
                    end_byte: ne,
                    fg: sp.fg,
                    bold: sp.bold,
                    italic: sp.italic,
                })
            } else {
                None
            }
        })
        .collect()
}

fn render_find_panel(
    canvas: &mut Canvas<'_>,
    text_engine: &mut TextEngine,
    state: &EditorState,
    layout: &UiLayout,
    focused: bool,
    mouse_pos: (f32, f32),
) {
    let t = &state.theme;
    canvas.fill_rect(layout.find_panel, t.panel_bg);
    canvas.fill_rect(
        Rect::new(0, layout.find_panel.y, layout.width, 1),
        t.panel_border,
    );

    let ui_font = 12.5 * layout.scale;

    // Draw Find input box
    let find_focused =
        focused && state.find.focus == FindFocus::FindInput && !state.palette.visible;
    let count_badge = if let Some(ref _err) = state.find.regex_error {
        "Regex err".to_string()
    } else if state.find.find_input.text.is_empty() {
        String::new()
    } else if state.find.matches.is_empty() {
        "No results".to_string()
    } else {
        let cur = state.find.current_match.map(|i| i + 1).unwrap_or(0);
        format!("{cur} of {}", state.find.matches.len())
    };
    draw_mini_input(
        canvas,
        text_engine,
        layout.find_input,
        &state.find.find_input,
        "Find... (Shift+Enter for newline)",
        &count_badge,
        find_focused,
        focused,
        t,
        layout,
    );

    if state.find.show_replace {
        let rep_focused =
            focused && state.find.focus == FindFocus::ReplaceInput && !state.palette.visible;
        draw_mini_input(
            canvas,
            text_engine,
            layout.replace_input,
            &state.find.replace_input,
            "Replace with...",
            "",
            rep_focused,
            focused,
            t,
            layout,
        );
    }

    // Draw buttons & toggles
    for &(id, rect) in &layout.find_buttons {
        let (label, active) = match id {
            FindButtonId::ToggleRegex => (".*", state.find.options.regex),
            FindButtonId::ToggleCase => ("Aa", state.find.options.case_sensitive),
            FindButtonId::ToggleWholeWord => ("\"\"", state.find.options.whole_word),
            FindButtonId::ToggleWrap => ("Wrap", state.find.options.wrap_around),
            FindButtonId::ToggleInSelection => ("InSel", state.find.options.in_selection),
            FindButtonId::TogglePreserveCase => ("Preserve Case", state.find.options.preserve_case),
            FindButtonId::FindPrev => ("Prev", false),
            FindButtonId::FindNext => ("Next", false),
            FindButtonId::FindAll => ("Find All", false),
            FindButtonId::ReplaceOne => ("Replace", false),
            FindButtonId::ReplaceAll => ("Replace All", false),
            FindButtonId::Close => ("×", false),
        };
        let bg = if active {
            t.button_active_bg
        } else {
            t.button_bg
        };
        let fg = if active && !t.is_dark {
            Rgba::rgb(255, 255, 255)
        } else {
            t.button_fg
        };
        canvas.fill_rect(rect, bg);
        if rect.contains(mouse_pos.0, mouse_pos.1) {
            // A tint of the text colour shows on any theme, and on buttons that are on
            canvas.fill_rect(rect, Rgba::rgba(fg.r, fg.g, fg.b, 45));
        }
        canvas.stroke_rect(rect, 1, t.panel_border);
        let tx = rect.x + layout.px(7.0);
        let ty = rect.y + (rect.h - layout.px(16.0)) / 2;
        canvas.with_clip(rect, |c| {
            text_engine.draw_ui_text(c, tx, ty, label, fg, ui_font * 0.92, false, active);
        });
    }
}

fn draw_mini_input(
    canvas: &mut Canvas<'_>,
    text_engine: &mut TextEngine,
    rect: Rect,
    input: &MiniInput,
    placeholder: &str,
    right_badge: &str,
    focused: bool,
    caret_visible: bool,
    t: &editor_core::UiTheme,
    layout: &UiLayout,
) {
    canvas.fill_rect(rect, t.input_bg);
    canvas.stroke_rect(
        rect,
        if focused { layout.px(1.5).max(1) } else { 1 },
        if focused {
            t.input_focus_border
        } else {
            t.panel_border
        },
    );

    let font_px = 13.0 * layout.scale;
    let ty = rect.y + (rect.h - layout.px(17.0)) / 2;
    let pad_x = layout.px(8.0);
    let badge_w = if right_badge.is_empty() {
        0
    } else {
        (right_badge.len() as f32 * 7.5 * layout.scale) as i32 + layout.px(12.0)
    };
    let text_clip = Rect::new(
        rect.x + pad_x,
        rect.y + 1,
        (rect.w - pad_x * 2 - badge_w).max(10),
        rect.h - 2,
    );

    // Visualize newlines cleanly inside single-row find box as ↵
    let display = input.text.replace('\n', "↵");

    canvas.with_clip(text_clip, |c| {
        if display.is_empty() {
            text_engine.draw_ui_text(
                c,
                text_clip.x,
                ty,
                placeholder,
                t.gutter_fg,
                font_px,
                false,
                false,
            );
        } else {
            let (sel_s, sel_e) = input.selection_range();
            let cw = text_engine.measure_mono_cell("monospace", font_px);
            if sel_s != sel_e {
                let sx = text_clip.x + (sel_s as f32 * cw).round() as i32;
                let sw = ((sel_e - sel_s) as f32 * cw).round() as i32;
                c.fill_rect(Rect::new(sx, rect.y + 3, sw, rect.h - 6), t.selection_bg);
            }
            text_engine.draw_ui_text(
                c,
                text_clip.x,
                ty,
                &display,
                t.editor_fg,
                font_px,
                true,
                false,
            );
            if focused && caret_visible {
                let cx = text_clip.x + (input.cursor as f32 * cw).round() as i32;
                c.ime_spot = Some(Rect::new(cx, rect.y + 4, cw as i32, rect.h - 8));
                c.caret_rect(
                    Rect::new(cx, rect.y + 4, layout.px(2.0).max(2), rect.h - 8),
                    t.caret,
                );
            }
        }
        if display.is_empty() && focused && caret_visible {
            c.ime_spot = Some(Rect::new(
                text_clip.x,
                rect.y + 4,
                layout.px(8.0),
                rect.h - 8,
            ));
            c.caret_rect(
                Rect::new(text_clip.x, rect.y + 4, layout.px(2.0).max(2), rect.h - 8),
                t.caret,
            );
        }
    });

    if !right_badge.is_empty() {
        let bx = rect.right() - badge_w + layout.px(4.0);
        text_engine.draw_ui_text(
            canvas,
            bx,
            ty + layout.px(1.0),
            right_badge,
            t.gutter_fg,
            font_px * 0.85,
            false,
            false,
        );
    }
}

fn render_status_bar(
    canvas: &mut Canvas<'_>,
    text_engine: &mut TextEngine,
    state: &EditorState,
    layout: &UiLayout,
    mouse_pos: (f32, f32),
) {
    let t = &state.theme;
    canvas.fill_rect(layout.status_bar, t.status_bar_bg);
    canvas.fill_rect(
        Rect::new(0, layout.status_bar.y, layout.width, 1),
        t.panel_border,
    );

    let doc = state.active_doc();
    let (line, col) = doc.buffer.char_to_line_col(doc.selections.primary().head);
    let sel_chars = doc.selections.total_selected_chars();
    let cursors = doc.selections.len();

    let mut left_parts = vec![format!("Ln {}, Col {}", line + 1, col + 1)];
    if cursors > 1 {
        left_parts.push(format!("{cursors} cursors"));
    }
    if sel_chars > 0 {
        left_parts.push(format!("{sel_chars} selected"));
    }
    left_parts.push(format_bytes(doc.buffer.len_bytes() as u64));
    if doc.is_large_file {
        left_parts.push("Large File".into());
    }
    if let Some(ref l) = doc.loading {
        left_parts.push(format!("Loading {}%", l.percent()));
    }
    if doc.saving.is_some() {
        left_parts.push("Saving...".into());
    }
    if state.find.visible && state.find.searching {
        left_parts.push("Searching...".into());
    }
    if let Some(ref msg) = state.status_message {
        left_parts.push(format!("|  {msg}"));
    }
    let left_text = left_parts.join("   ");

    let font_px = 12.0 * layout.scale;
    let ty = layout.status_bar.y + (layout.status_bar.h - layout.px(15.0)) / 2;
    let left_limit = layout
        .status_pills
        .last()
        .map(|(_, r)| r.x - layout.px(12.0))
        .unwrap_or(layout.width);
    canvas.with_clip(
        Rect::new(
            layout.px(10.0),
            layout.status_bar.y,
            (left_limit - layout.px(10.0)).max(0),
            layout.status_bar.h,
        ),
        |c| {
            text_engine.draw_ui_text(
                c,
                layout.px(10.0),
                ty,
                &left_text,
                t.status_bar_fg,
                font_px,
                false,
                false,
            );
        },
    );

    // Clickable right pills: INS/OVR, Indent, EOL, Encoding, Syntax
    for &(id, rect) in &layout.status_pills {
        let hover = rect.contains(mouse_pos.0, mouse_pos.1);
        let is_ovr_active = id == StatusPillId::InputMode && state.overwrite_mode;
        if hover {
            canvas.fill_rect(rect, t.tab_hover_bg);
        }
        let label = match id {
            StatusPillId::InputMode => {
                if state.overwrite_mode {
                    "OVR".to_string()
                } else {
                    "INS".to_string()
                }
            }
            StatusPillId::Indent => {
                if doc.insert_spaces {
                    format!("Spaces: {}", doc.tab_size)
                } else {
                    format!("Tab Size: {}", doc.tab_size)
                }
            }
            StatusPillId::LineEnding => doc.line_ending_label(),
            StatusPillId::Encoding => doc.encoding_label(),
            StatusPillId::Syntax => doc.syntax_name.clone(),
        };
        let fg = if is_ovr_active {
            t.tab_dirty_dot
        } else if hover {
            t.status_bar_accent
        } else {
            t.status_bar_fg
        };
        canvas.with_clip(rect, |c| {
            text_engine.draw_ui_text(
                c,
                rect.x + layout.px(8.0),
                ty,
                &label,
                fg,
                font_px,
                false,
                is_ovr_active,
            );
        });
    }
}

fn render_palette(
    canvas: &mut Canvas<'_>,
    text_engine: &mut TextEngine,
    state: &EditorState,
    layout: &UiLayout,
    caret_visible: bool,
    mouse_pos: (f32, f32),
) {
    let t = &state.theme;
    // Soft shadow behind floating palette
    let shadow = Rect::new(
        layout.palette_box.x + layout.px(4.0),
        layout.palette_box.y + layout.px(6.0),
        layout.palette_box.w,
        layout.palette_box.h,
    );
    canvas.fill_rect(shadow, Rgba::rgba(0, 0, 0, 110));
    canvas.fill_rect(layout.palette_box, t.palette_bg);
    canvas.stroke_rect(layout.palette_box, 1, t.input_focus_border);

    let badge = match state.palette.mode {
        PaletteMode::GoToLine => "Enter to jump",
        PaletteMode::ReopenEncoding => "Reopen",
        PaletteMode::SaveEncoding => "Save as",
        _ => "",
    };
    draw_mini_input(
        canvas,
        text_engine,
        layout.palette_input,
        &state.palette.input,
        &state.palette.placeholder,
        badge,
        true,
        caret_visible,
        t,
        layout,
    );

    let font_px = 13.0 * layout.scale;
    for &(idx, rect) in &layout.palette_items {
        let Some(item) = state.palette.items.get(idx) else {
            continue;
        };
        let is_sel = idx == state.palette.selected;
        if is_sel {
            canvas.fill_rect(rect, t.palette_selected_bg);
        }
        if rect.contains(mouse_pos.0, mouse_pos.1) {
            // Weaker than the selected row, which Enter runs
            let c = t.editor_fg;
            canvas.fill_rect(rect, Rgba::rgba(c.r, c.g, c.b, 25));
        }
        let ty = rect.y + (rect.h - layout.px(17.0)) / 2;
        let label_fg = if is_sel { t.tab_fg } else { t.editor_fg };
        canvas.with_clip(rect, |c| {
            text_engine.draw_ui_text(
                c,
                rect.x + layout.px(10.0),
                ty,
                &item.label,
                label_fg,
                font_px,
                false,
                is_sel,
            );
            if let Some(right) = item.shortcut.as_ref().or(item.detail.as_ref()) {
                let rw = (right.len() as f32 * 7.2 * layout.scale) as i32 + layout.px(14.0);
                text_engine.draw_ui_text(
                    c,
                    rect.right() - rw,
                    ty + layout.px(1.0),
                    right,
                    t.gutter_fg,
                    font_px * 0.88,
                    true,
                    false,
                );
            }
        });
    }
}

fn render_confirm_close_modal(
    canvas: &mut Canvas<'_>,
    text_engine: &mut TextEngine,
    state: &EditorState,
    layout: &UiLayout,
    mouse_pos: (f32, f32),
) {
    let Some(ref dlg) = state.confirm_close else {
        return;
    };
    let t = &state.theme;

    // Subtle full-window dimmed backdrop
    let full = Rect::new(0, 0, canvas.width, canvas.clip.h);
    canvas.fill_rect(full, Rgba::rgba(0, 0, 0, 105));

    // Modal shadow & box
    let b = layout.confirm_box;
    let shadow = Rect::new(b.x + layout.px(4.0), b.y + layout.px(6.0), b.w, b.h);
    canvas.fill_rect(shadow, Rgba::rgba(0, 0, 0, 130));
    canvas.fill_rect(b, t.palette_bg);
    canvas.stroke_rect(b, 1, t.input_focus_border);

    let (title, subtitle) = dlg.message();
    let title_font = 13.5 * layout.scale;
    let sub_font = 12.0 * layout.scale;

    let text_clip = Rect::new(
        b.x + layout.px(18.0),
        b.y + layout.px(14.0),
        (b.w - layout.px(36.0)).max(20),
        layout.px(60.0),
    );
    canvas.with_clip(text_clip, |c| {
        text_engine.draw_ui_text(
            c,
            text_clip.x,
            b.y + layout.px(18.0),
            &title,
            t.tab_fg,
            title_font,
            false,
            true,
        );
        text_engine.draw_ui_text(
            c,
            text_clip.x,
            b.y + layout.px(46.0),
            subtitle,
            t.menu_muted_fg,
            sub_font,
            false,
            false,
        );
    });

    let btn_font = 12.5 * layout.scale;
    for (i, (&rect, &(label, _))) in layout.confirm_buttons.iter().zip(dlg.buttons()).enumerate() {
        let is_sel = dlg.selected_btn == i;
        let is_hover = rect.contains(mouse_pos.0, mouse_pos.1);
        let bg = if is_sel {
            t.button_active_bg
        } else if is_hover {
            t.menu_hover_bg
        } else {
            t.button_bg
        };
        canvas.fill_rect(rect, bg);
        canvas.stroke_rect(
            rect,
            1,
            if is_sel {
                t.input_focus_border
            } else {
                t.panel_border
            },
        );
        let fg = if is_sel && !t.is_dark {
            Rgba::rgb(255, 255, 255)
        } else {
            t.button_fg
        };
        let label_w = (label.len() as f32) * 7.0 * layout.scale;
        let tx = rect.x + ((rect.w as f32 - label_w) * 0.5).max(8.0) as i32;
        let ty = rect.y + (rect.h - layout.px(16.0)) / 2;
        canvas.with_clip(rect, |c| {
            text_engine.draw_ui_text(c, tx, ty, label, fg, btn_font, false, is_sel);
        });
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_core::{Command, PaletteMode, Selection, SelectionSet};

    #[test]
    fn test_headless_render_all_ui_states() {
        editor_core::test_support::isolate_config_dir();
        let mut state = EditorState::new(&[]);
        state.active_doc_mut().insert_text(
            "fn main() {\n    let msg = \"Hello subnotepad!\";\n    println!(\"{msg}\");\n}\n",
            None,
        );
        state
            .active_doc_mut()
            .set_syntax("Rust".into(), "base16-ocean.dark");

        let mut text_engine = TextEngine::new();
        let w = 1024usize;
        let h = 640usize;
        let mut pixels = vec![0u32; w * h];

        // 1. Standard editor + syntax highlighting + Find/Replace open
        state.open_find_panel(true);
        state.find.find_input.set_text("msg".into());
        state.find.invalidate();
        state.refresh_find_matches();

        let menu_state = MenuState {
            open_top: Some(0),
            open_submenu: Some(4), // File -> Reopen with Encoding
            ..MenuState::default()
        };
        let char_w = text_engine.measure_mono_cell("monospace", 14.0);
        let layout = UiLayout::compute(&state, &menu_state, w as i32, h as i32, 1.0, char_w);
        {
            let mut canvas = Canvas::new(&mut pixels, w, h);
            render_frame(
                &mut canvas,
                &mut text_engine,
                &mut state,
                &menu_state,
                &layout,
                true,
                true,
                (100.0, 100.0),
            );
        }
        assert!(
            pixels.iter().any(|&p| p != pixels[0]),
            "rendered frame should have varied pixels"
        );

        // 2. Word Wrap ON + Overwrite Mode ON + Command Palette open + Light Theme
        state.execute_command(Command::ToggleWordWrap);
        state.execute_command(Command::ToggleOverwrite);
        assert!(state.overwrite_mode);
        state.open_palette(PaletteMode::ReopenEncoding);
        state.palette.input.set_text("utf".into());
        state.rebuild_palette_items();
        let closed_menu = MenuState::default();
        let layout2 =
            UiLayout::compute(&state, &closed_menu, w as i32, h as i32, 1.5, char_w * 1.5);
        {
            let mut canvas = Canvas::new(&mut pixels, w, h);
            render_frame(
                &mut canvas,
                &mut text_engine,
                &mut state,
                &closed_menu,
                &layout2,
                true,
                false,
                (200.0, 200.0),
            );
        }
        assert!(!state.palette.items.is_empty());

        // Also render Overwrite block/underline caret in editor viewport (palette closed)
        state.palette.visible = false;
        {
            let mut canvas = Canvas::new(&mut pixels, w, h);
            render_frame(
                &mut canvas,
                &mut text_engine,
                &mut state,
                &closed_menu,
                &layout2,
                true,
                false,
                (200.0, 200.0),
            );
        }

        // 3. Pinned tab + Right-click Tab Context Menu + Unsaved-changes modal + Scrollbar ticks
        state.toggle_pin_tab(0);
        let tab_ctx_menu = MenuState {
            tab_context: Some((0, 40, 58)),
            ..MenuState::default()
        };
        let layout_ctx = UiLayout::compute(&state, &tab_ctx_menu, w as i32, h as i32, 1.0, char_w);
        {
            let mut canvas = Canvas::new(&mut pixels, w, h);
            render_frame(
                &mut canvas,
                &mut text_engine,
                &mut state,
                &tab_ctx_menu,
                &layout_ctx,
                true,
                false,
                (80.0, 80.0),
            );
        }

        state.toggle_pin_tab(0);
        state.execute_command(Command::CloseTab);
        assert!(state.confirm_close.is_some());
        let layout3 = UiLayout::compute(&state, &closed_menu, w as i32, h as i32, 1.0, char_w);
        let dialog = state.confirm_close.as_ref().unwrap();
        assert_eq!(layout3.confirm_buttons.len(), dialog.buttons().len());
        for pair in layout3.confirm_buttons.windows(2) {
            assert!(
                pair[0].right() < pair[1].x,
                "in reading order, not overlapping"
            );
        }
        {
            let mut canvas = Canvas::new(&mut pixels, w, h);
            render_frame(
                &mut canvas,
                &mut text_engine,
                &mut state,
                &closed_menu,
                &layout3,
                true,
                false,
                (500.0, 320.0),
            );
        }
    }

    #[test]
    fn buttons_and_palette_rows_show_which_one_is_under_the_mouse() {
        editor_core::test_support::isolate_config_dir();
        let mut state = EditorState::new(&[]);
        state.open_find_panel(true);
        check_hover(&mut state, |layout| {
            layout.find_buttons.iter().map(|b| b.1).collect()
        });
        state.open_palette(PaletteMode::ReopenEncoding);
        check_hover(&mut state, |layout| {
            layout.palette_items.iter().map(|i| i.1).collect()
        });
    }

    /// Each of these places must look different with the mouse on it.
    fn check_hover(state: &mut EditorState, places: impl Fn(&UiLayout) -> Vec<Rect>) {
        let mut text_engine = TextEngine::new();
        let (w, h) = (1024usize, 640usize);
        let menu = MenuState::default();
        let char_w = text_engine.measure_mono_cell("monospace", 14.0);
        let layout = UiLayout::compute(state, &menu, w as i32, h as i32, 1.0, char_w);
        let mut render = |mouse: (f32, f32)| {
            let mut pixels = vec![0u32; w * h];
            let mut canvas = Canvas::new(&mut pixels, w, h);
            render_frame(
                &mut canvas,
                &mut text_engine,
                state,
                &menu,
                &layout,
                true,
                true,
                mouse,
            );
            pixels
        };
        let away = render((-1.0, -1.0));
        let places = places(&layout);
        assert!(!places.is_empty());
        for r in places {
            let over = render(((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32));
            let corner = (r.y + 2) as usize * w + (r.x + 2) as usize;
            assert_ne!(over[corner], away[corner]);
        }
    }

    /// A blink repaint (last frame without carets + the recorded caret rects) must look exactly
    /// like rendering the whole frame with carets on, for every kind of caret.
    #[test]
    fn caret_overlay_matches_a_full_render() {
        editor_core::test_support::isolate_config_dir();
        let mut state = EditorState::new(&[]);
        state
            .active_doc_mut()
            .insert_text("alpha beta\n\tgamma 日本\ndelta\n", None);
        // Three carets, one after a wide character
        state.active_doc_mut().selections = SelectionSet::from_vec(
            vec![
                Selection::caret(3),
                Selection::range(11, 14),
                Selection::caret(19),
            ],
            0,
        );
        let mut text_engine = TextEngine::new();
        let (w, h) = (800usize, 500usize);
        let menu = MenuState::default();
        let char_w = text_engine.measure_mono_cell("monospace", 14.0);

        let mut check = |state: &mut EditorState, find_focused: bool, what: &str| {
            let layout = UiLayout::compute(state, &menu, w as i32, h as i32, 1.0, char_w);
            let mut render = |on: bool, out: &mut Vec<u32>| {
                let mut canvas = Canvas::new(out, w, h);
                render_frame(
                    &mut canvas,
                    &mut text_engine,
                    state,
                    &menu,
                    &layout,
                    on,
                    find_focused,
                    (0.0, 0.0),
                );
                (canvas.blink_marks.clone(), canvas.ime_spot)
            };
            let mut full = vec![0u32; w * h];
            let (marks_on, _) = render(true, &mut full);
            let mut base = vec![0u32; w * h];
            let (marks, spot) = render(false, &mut base);
            assert!(!marks.is_empty(), "{what}: carets recorded");
            assert_eq!(marks, marks_on, "{what}: same carets either phase");
            assert!(spot.is_some(), "{what}: input-method spot");
            assert_ne!(base, full, "{what}: carets visible in the full render");
            let mut canvas = Canvas::new(&mut base, w, h);
            for &(r, c) in &marks {
                canvas.fill_rect(r, c);
            }
            assert!(base == full, "{what}: overlay differs from a full render");
        };

        check(&mut state, false, "insert carets");
        state.execute_command(Command::ToggleOverwrite);
        check(&mut state, false, "overwrite carets");
        state.open_find_panel(false);
        state.find.find_input.set_text("ga".into());
        check(&mut state, true, "find input caret");
        state.open_palette(PaletteMode::Commands);
        check(&mut state, false, "palette caret");
    }
}
