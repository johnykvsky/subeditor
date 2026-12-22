use std::collections::HashMap;

use cosmic_text::{
    Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, Style, SwashCache, Weight, Wrap,
};
use editor_core::cells::{Cell, Cells};
use editor_core::{HighlightSpan, Rgba};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x as f32
            && px < self.right() as f32
            && py >= self.y as f32
            && py < self.bottom() as f32
    }

    pub fn intersect(self, other: Self) -> Self {
        let x1 = self.x.max(other.x);
        let y1 = self.y.max(other.y);
        let x2 = self.right().min(other.right());
        let y2 = self.bottom().min(other.bottom());
        Self::new(x1, y1, (x2 - x1).max(0), (y2 - y1).max(0))
    }
}

/// Fast CPU pixel canvas writing `0x00RRGGBB` directly into a `softbuffer` surface buffer.
pub struct Canvas<'a> {
    pub pixels: &'a mut [u32],
    pub width: i32,
    pub clip: Rect,
    /// Whether blinking carets are in their "on" phase.
    pub caret_on: bool,
    /// Every blinking-caret rectangle of the frame (already clipped), drawn or not, so a blink can
    /// repaint just those pixels.
    pub blink_marks: Vec<(Rect, Rgba)>,
    /// Caret of the input that receives typed text, for placing the input-method window.
    pub ime_spot: Option<Rect>,
}

impl<'a> Canvas<'a> {
    pub fn new(pixels: &'a mut [u32], width: usize, height: usize) -> Self {
        let w = width as i32;
        let h = height as i32;
        Self {
            pixels,
            width: w,
            clip: Rect::new(0, 0, w, h),
            caret_on: true,
            blink_marks: Vec::new(),
            ime_spot: None,
        }
    }

    /// Part of a blinking caret: recorded for blink-only repaints, drawn when `caret_on`.
    pub fn caret_rect(&mut self, rect: Rect, color: Rgba) {
        let visible = rect.intersect(self.clip);
        if visible.w > 0 && visible.h > 0 {
            self.blink_marks.push((visible, color));
        }
        if self.caret_on {
            self.fill_rect(rect, color);
        }
    }

    pub fn with_clip<F>(&mut self, rect: Rect, f: F)
    where
        F: FnOnce(&mut Self),
    {
        let prev = self.clip;
        self.clip = prev.intersect(rect);
        f(self);
        self.clip = prev;
    }

    pub fn clear(&mut self, color: Rgba) {
        self.pixels.fill(color.to_u32_rgb());
    }

    pub fn fill_rect(&mut self, rect: Rect, color: Rgba) {
        if color.a == 0 {
            return;
        }
        let r = rect.intersect(self.clip);
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        if color.a == 255 {
            let px = color.to_u32_rgb();
            let stride = self.width as usize;
            for y in r.y..r.bottom() {
                let row_start = (y as usize) * stride + (r.x as usize);
                self.pixels[row_start..row_start + (r.w as usize)].fill(px);
            }
        } else {
            let stride = self.width as usize;
            let a = color.a as u32;
            let inv_a = 255 - a;
            let sr = color.r as u32 * a;
            let sg = color.g as u32 * a;
            let sb = color.b as u32 * a;
            for y in r.y..r.bottom() {
                let row = (y as usize) * stride;
                for x in r.x..r.right() {
                    let idx = row + x as usize;
                    let dst = self.pixels[idx];
                    let dr = (dst >> 16) & 0xFF;
                    let dg = (dst >> 8) & 0xFF;
                    let db = dst & 0xFF;
                    let out_r = (sr + dr * inv_a) / 255;
                    let out_g = (sg + dg * inv_a) / 255;
                    let out_b = (sb + db * inv_a) / 255;
                    self.pixels[idx] = (out_r << 16) | (out_g << 8) | out_b;
                }
            }
        }
    }

    pub fn stroke_rect(&mut self, rect: Rect, thickness: i32, color: Rgba) {
        if rect.w <= 0 || rect.h <= 0 || thickness <= 0 {
            return;
        }
        self.fill_rect(Rect::new(rect.x, rect.y, rect.w, thickness), color);
        self.fill_rect(
            Rect::new(rect.x, rect.bottom() - thickness, rect.w, thickness),
            color,
        );
        self.fill_rect(Rect::new(rect.x, rect.y, thickness, rect.h), color);
        self.fill_rect(
            Rect::new(rect.right() - thickness, rect.y, thickness, rect.h),
            color,
        );
    }

    pub fn fill_circle(&mut self, cx: i32, cy: i32, radius: i32, color: Rgba) {
        let r2 = radius * radius;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy <= r2 {
                    self.blend_pixel(cx + dx, cy + dy, color.r, color.g, color.b, color.a);
                }
            }
        }
    }

    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        if a == 0
            || x < self.clip.x
            || x >= self.clip.right()
            || y < self.clip.y
            || y >= self.clip.bottom()
        {
            return;
        }
        let idx = (y as usize) * (self.width as usize) + (x as usize);
        if a == 255 {
            self.pixels[idx] = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
        } else {
            let dst = self.pixels[idx];
            let a32 = a as u32;
            let inv = 255 - a32;
            let dr = (dst >> 16) & 0xFF;
            let dg = (dst >> 8) & 0xFF;
            let db = dst & 0xFF;
            let or = (r as u32 * a32 + dr * inv) / 255;
            let og = (g as u32 * a32 + dg * inv) / 255;
            let ob = (b as u32 * a32 + db * inv) / 255;
            self.pixels[idx] = (or << 16) | (og << 8) | ob;
        }
    }
}

/// Everything that affects how a line is shaped. UI text takes its color at draw time, so only
/// code lines (which bake colors into spans) include it.
#[derive(PartialEq, Eq, Hash)]
struct ShapeKey {
    text: String,
    /// `None` for UI text, `Some(font family)` for code lines
    code_family: Option<String>,
    size_bits: u32,
    line_height_bits: u32,
    monospace: bool,
    bold: bool,
    default_fg: Option<[u8; 4]>,
    spans: Vec<(usize, usize, [u8; 4], bool, bool)>,
}

/// Shaped lines per generation; comfortably more than one screenful.
const SHAPE_CACHE_GENERATION: usize = 1024;

/// Two-generation cache: lines still in use are carried over, the rest are dropped when the
/// current generation fills up.
#[derive(Default)]
struct ShapeCache {
    current: HashMap<ShapeKey, Buffer>,
    previous: HashMap<ShapeKey, Buffer>,
}

impl ShapeCache {
    /// Mutable because `Buffer::draw` takes `&mut self` (it re-shapes first if anything changed;
    /// for a cached, already shaped buffer that is a no-op).
    fn get_or_shape(&mut self, key: ShapeKey, shape: impl FnOnce() -> Buffer) -> &mut Buffer {
        if !self.current.contains_key(&key) {
            if self.current.len() >= SHAPE_CACHE_GENERATION {
                self.previous = std::mem::take(&mut self.current);
            }
            let buf = self.previous.remove(&key).unwrap_or_else(shape);
            return self.current.entry(key).or_insert(buf);
        }
        self.current.get_mut(&key).expect("key checked above")
    }
}

/// High-quality text shaping and glyph rasterization engine powered by `cosmic-text`.
pub struct TextEngine {
    pub font_system: FontSystem,
    pub swash_cache: SwashCache,
    cached_font_family: String,
    cached_font_size: f32,
    pub mono_char_width: f32,
    cached_has_italic: bool,
    cached_has_bold: bool,
    shaped: ShapeCache,
}

impl TextEngine {
    pub fn new() -> Self {
        let mut font_system = FontSystem::new();
        pin_generic_families(font_system.db_mut());
        let mut engine = Self {
            font_system,
            swash_cache: SwashCache::new(),
            cached_font_family: String::new(),
            cached_font_size: 0.0,
            mono_char_width: 8.5,
            cached_has_italic: true,
            cached_has_bold: true,
            shaped: ShapeCache::default(),
        };
        engine.measure_mono_cell("monospace", 14.0);
        engine
    }

    pub fn measure_mono_cell(&mut self, font_family: &str, font_size: f32) -> f32 {
        if self.cached_font_family == font_family
            && (self.cached_font_size - font_size).abs() < 0.01
        {
            return self.mono_char_width;
        }
        let metrics = Metrics::new(font_size, (font_size * 1.4).round());
        let mut buf = Buffer::new(&mut self.font_system, metrics);
        let family = family_from_str(font_family);
        let attrs = Attrs::new().family(family);
        buf.set_wrap(Wrap::None);
        buf.set_text("MMMMMMMMMM", &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);

        let mut width = font_size * 0.6;
        if let Some(run) = buf.layout_runs().next() {
            if run.line_w > 0.0 {
                width = run.line_w / 10.0;
            }
        }

        // Check whether the resolved family has native Bold / Italic faces so syntax styles
        // never fall back to a proportional sans-serif font when a face (e.g. FiraCode Italic) is absent.
        let resolved_name = self.font_system.db().family_name(&family).to_string();
        let mut has_italic = false;
        let mut has_bold = false;
        for face in self.font_system.db().faces() {
            if face
                .families
                .iter()
                .any(|(fam, _)| fam.eq_ignore_ascii_case(&resolved_name))
            {
                if face.style != Style::Normal {
                    has_italic = true;
                }
                if face.weight.0 >= 600 {
                    has_bold = true;
                }
            }
        }

        self.cached_font_family = font_family.to_string();
        self.cached_font_size = font_size;
        self.cached_has_italic = has_italic;
        self.cached_has_bold = has_bold;
        self.mono_char_width = width.max(4.0);
        self.mono_char_width
    }

    /// Draw single-line UI text (labels, tabs, gutter, status bar, palette).
    pub fn draw_ui_text(
        &mut self,
        canvas: &mut Canvas<'_>,
        x: i32,
        y: i32,
        text: &str,
        color: Rgba,
        font_size: f32,
        monospace: bool,
        bold: bool,
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let line_h = (font_size * 1.35).round().max(font_size + 2.0);
        let key = ShapeKey {
            text: text.to_string(),
            code_family: None,
            size_bits: font_size.to_bits(),
            line_height_bits: line_h.to_bits(),
            monospace,
            bold,
            default_fg: None,
            spans: Vec::new(),
        };
        let font_system = &mut self.font_system;
        let buf = self.shaped.get_or_shape(key, || {
            let mut buf = Buffer::new(font_system, Metrics::new(font_size, line_h));
            buf.set_wrap(Wrap::None);
            let mut attrs = Attrs::new().family(if monospace {
                Family::Monospace
            } else {
                Family::SansSerif
            });
            if bold {
                attrs = attrs.weight(Weight::BOLD);
            }
            buf.set_text(text, &attrs, Shaping::Advanced, None);
            buf.shape_until_scroll(font_system, false);
            buf
        });

        let c = Color::rgba(color.r, color.g, color.b, color.a);
        let w = buf.layout_runs().next().map(|r| r.line_w).unwrap_or(0.0);
        buf.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            c,
            |gx, gy, _gw, _gh, col| {
                canvas.blend_pixel(x + gx, y + gy, col.r(), col.g(), col.b(), col.a());
            },
        );
        w
    }

    /// Draw a syntax-highlighted code line. Characters whose font may not follow the monospace grid
    /// (wide ones, emoji, symbols) are placed at their screen column one by one, so carets and
    /// selections line up; everything else is shaped in one go.
    pub fn draw_code_line(
        &mut self,
        canvas: &mut Canvas<'_>,
        x: i32,
        y: i32,
        text: &str,
        spans: &[HighlightSpan],
        default_fg: Rgba,
        font_family: &str,
        font_size: f32,
        line_height_px: f32,
    ) {
        let off_grid = |c: &Cell| c.width != 1 || c.text.starts_with(|ch| ch >= '\u{2000}');
        let mut draw = |piece: &str, start: usize, vcol: usize, char_w: f32, me: &mut Self| {
            let end = start + piece.len();
            let piece_spans: Vec<HighlightSpan> = spans
                .iter()
                .filter(|s| s.start_byte < end && s.end_byte > start)
                .map(|s| HighlightSpan {
                    start_byte: s.start_byte.max(start) - start,
                    end_byte: s.end_byte.min(end) - start,
                    ..s.clone()
                })
                .collect();
            let px = x + (vcol as f32 * char_w).round() as i32;
            me.draw_code_run(
                canvas,
                px,
                y,
                piece,
                &piece_spans,
                default_fg,
                font_family,
                font_size,
                line_height_px,
            );
        };
        if text.is_ascii() {
            draw(text, 0, 0, 0.0, self);
            return;
        }
        let char_w = self.measure_mono_cell(font_family, font_size);
        let (mut run_start, mut run_vcol) = (0, 0);
        let mut byte = 0;
        for c in Cells::new(text, 0, 1) {
            let end = byte + c.text.len();
            if off_grid(&c) {
                draw(&text[run_start..byte], run_start, run_vcol, char_w, self);
                draw(c.text, byte, c.vcol, char_w, self);
                (run_start, run_vcol) = (end, c.vcol + c.width);
            }
            byte = end;
        }
        draw(&text[run_start..], run_start, run_vcol, char_w, self);
    }

    /// Draw part of a code line with rich spans in one shaping pass.
    fn draw_code_run(
        &mut self,
        canvas: &mut Canvas<'_>,
        x: i32,
        y: i32,
        text: &str,
        spans: &[HighlightSpan],
        default_fg: Rgba,
        font_family: &str,
        font_size: f32,
        line_height_px: f32,
    ) {
        if text.is_empty() {
            return;
        }
        let rgba = |c: Rgba| [c.r, c.g, c.b, c.a];
        let key = ShapeKey {
            text: text.to_string(),
            code_family: Some(font_family.to_string()),
            size_bits: font_size.to_bits(),
            line_height_bits: line_height_px.to_bits(),
            monospace: true,
            bold: false,
            default_fg: Some(rgba(default_fg)),
            spans: spans
                .iter()
                .map(|s| (s.start_byte, s.end_byte, rgba(s.fg), s.bold, s.italic))
                .collect(),
        };
        let (has_bold, has_italic) = (self.cached_has_bold, self.cached_has_italic);
        let font_system = &mut self.font_system;
        let buf = self.shaped.get_or_shape(key, || {
            let mut buf = Buffer::new(font_system, Metrics::new(font_size, line_height_px));
            buf.set_wrap(Wrap::None);
            let base = Attrs::new()
                .family(family_from_str(font_family))
                .color(Color::rgba(
                    default_fg.r,
                    default_fg.g,
                    default_fg.b,
                    default_fg.a,
                ));

            if spans.is_empty() {
                buf.set_text(text, &base, Shaping::Advanced, None);
            } else {
                let mut rich: Vec<(&str, Attrs)> = Vec::with_capacity(spans.len() + 2);
                let mut cursor = 0usize;
                for sp in spans {
                    let s = sp.start_byte.min(text.len());
                    let e = sp.end_byte.min(text.len());
                    if s > cursor && text.is_char_boundary(cursor) && text.is_char_boundary(s) {
                        rich.push((&text[cursor..s], base.clone()));
                    }
                    if e > s && text.is_char_boundary(s) && text.is_char_boundary(e) {
                        let mut a = base
                            .clone()
                            .color(Color::rgba(sp.fg.r, sp.fg.g, sp.fg.b, sp.fg.a));
                        if sp.bold && has_bold {
                            a = a.weight(Weight::BOLD);
                        }
                        if sp.italic && has_italic {
                            a = a.style(Style::Italic);
                        }
                        rich.push((&text[s..e], a));
                        cursor = e;
                    }
                }
                if cursor < text.len() && text.is_char_boundary(cursor) {
                    rich.push((&text[cursor..], base.clone()));
                }
                buf.set_rich_text(rich, &base, Shaping::Advanced, None);
            }
            buf.shape_until_scroll(font_system, false);
            buf
        });

        let fallback = Color::rgba(default_fg.r, default_fg.g, default_fg.b, default_fg.a);
        buf.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            fallback,
            |gx, gy, _gw, _gh, col| {
                canvas.blend_pixel(x + gx, y + gy, col.r(), col.g(), col.b(), col.a());
            },
        );
    }
}

fn family_from_str(name: &str) -> Family<'_> {
    match name.trim().to_ascii_lowercase().as_str() {
        "" | "monospace" => Family::Monospace,
        "sans-serif" | "sans" => Family::SansSerif,
        "serif" => Family::Serif,
        _ => Family::Name(name),
    }
}

/// Point the generic families (`monospace`, `sans-serif`, `serif`) at installed fonts.
///
/// cosmic-text hardcodes them (0.19: Noto Sans Mono, Open Sans, DejaVu Serif) whether or not those
/// fonts exist. When one is missing it falls back to some other font, and for monospace that
/// fallback ignores the style: with Noto Sans Mono absent, plain `monospace` came out as
/// "Liberation Mono Italic". So: the desktop's choice from fontconfig where there is one, else the
/// first installed font from a per-platform list. Monospace only accepts a family with an upright
/// face, so the editor text can never end up italic.
fn pin_generic_families(db: &mut cosmic_text::fontdb::Database) {
    use cosmic_text::fontdb::Style as DbStyle;

    let installed = |db: &cosmic_text::fontdb::Database, family: &str, need_mono: bool| {
        db.faces().any(|f| {
            f.style == DbStyle::Normal
                && (!need_mono || f.monospaced)
                && f.families
                    .iter()
                    .any(|(n, _)| n.eq_ignore_ascii_case(family))
        })
    };
    let pick = |db: &cosmic_text::fontdb::Database, generic: &str, list: &[&str], mono: bool| {
        system_font_for(generic)
            .into_iter()
            .chain(list.iter().map(|s| s.to_string()))
            .find(|family| installed(db, family, mono))
    };

    if let Some(f) = pick(db, "monospace", MONOSPACE_FONTS, true).or_else(|| {
        // Last resort: any upright monospaced face at all
        db.faces()
            .find(|f| f.monospaced && f.style == DbStyle::Normal)
            .and_then(|f| f.families.first().map(|(n, _)| n.clone()))
    }) {
        db.set_monospace_family(f);
    }
    if let Some(f) = pick(db, "sans-serif", SANS_SERIF_FONTS, false) {
        db.set_sans_serif_family(f);
    }
    if let Some(f) = pick(db, "serif", SERIF_FONTS, false) {
        db.set_serif_family(f);
    }
}

#[cfg(target_os = "macos")]
const MONOSPACE_FONTS: &[&str] = &["Menlo", "SF Mono", "Monaco", "Courier New"];
#[cfg(target_os = "macos")]
const SANS_SERIF_FONTS: &[&str] = &["Helvetica Neue", "Helvetica", "Arial"];
#[cfg(target_os = "macos")]
const SERIF_FONTS: &[&str] = &["Times New Roman", "Times", "Georgia"];

#[cfg(target_os = "windows")]
const MONOSPACE_FONTS: &[&str] = &["Cascadia Mono", "Consolas", "Courier New"];
#[cfg(target_os = "windows")]
const SANS_SERIF_FONTS: &[&str] = &["Segoe UI", "Arial"];
#[cfg(target_os = "windows")]
const SERIF_FONTS: &[&str] = &["Times New Roman", "Georgia"];

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const MONOSPACE_FONTS: &[&str] = &[
    "DejaVu Sans Mono",
    "Noto Sans Mono",
    "Liberation Mono",
    "Ubuntu Mono",
    "Fira Mono",
];
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const SANS_SERIF_FONTS: &[&str] = &[
    "DejaVu Sans",
    "Noto Sans",
    "Cantarell",
    "Ubuntu",
    "Open Sans",
    "Liberation Sans",
];
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const SERIF_FONTS: &[&str] = &["DejaVu Serif", "Noto Serif", "Liberation Serif"];

/// The desktop's font for a generic family, as fontconfig resolves it (honoring the user's
/// fonts.conf). `None` where fontconfig isn't available.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn system_font_for(generic: &str) -> Option<String> {
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{family[0]}", generic])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let family = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !family.is_empty()).then_some(family)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn system_font_for(_generic: &str) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever font draws the wide characters, the text after them stays on the grid.
    #[test]
    fn text_after_wide_characters_starts_at_its_column() {
        let mut engine = TextEngine::new();
        let char_w = engine.measure_mono_cell("monospace", 14.0);
        let (w, h) = (300, 24);
        let mut draw = |text: &str| {
            let mut pixels = vec![0u32; w * h];
            let mut canvas = Canvas::new(&mut pixels, w, h);
            let white = Rgba::rgb(255, 255, 255);
            engine.draw_code_line(&mut canvas, 0, 0, text, &[], white, "monospace", 14.0, 20.0);
            pixels
        };
        let wide = draw("\u{6f22}\u{1f642}\u{2192}xyz");
        let plain = draw("     xyz");
        let from = (char_w * 5.5) as usize;
        let ink = |p: &[u32]| -> Vec<bool> {
            (0..w * h)
                .filter(|i| i % w >= from)
                .map(|i| p[i] != 0)
                .collect()
        };
        let (a, b) = (ink(&wide), ink(&plain));
        assert!(b.contains(&true));
        // Rounding to whole pixels may shift the glyphs by one
        let near = |i: usize| b[i] || (i > 0 && b[i - 1]) || b.get(i + 1) == Some(&true);
        assert!((0..a.len()).filter(|&i| a[i]).all(near));
        assert!(a.contains(&true));
    }
}
