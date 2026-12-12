//! A4 portrait page dimensions, margins, colour palette, rich text wrapping, and multi-page
//! repeating-header table layout engine (`slipsurface.report.pdf`).

use ssiq_core::parse_hex_color;

use crate::fonts::{FontSet, FontStyle};

/// Points per millimetre (`72 / 25.4`).
pub const PT_PER_MM: f64 = 72.0 / 25.4;

pub const A4_WIDTH_PT: f64 = 210.0 * PT_PER_MM;
pub const A4_HEIGHT_PT: f64 = 297.0 * PT_PER_MM;

pub const MARGIN_LEFT_PT: f64 = 18.0 * PT_PER_MM;
pub const MARGIN_RIGHT_PT: f64 = 18.0 * PT_PER_MM;
pub const MARGIN_TOP_PT: f64 = 24.0 * PT_PER_MM;
pub const MARGIN_BOTTOM_PT: f64 = 20.0 * PT_PER_MM;

/// Usable content frame width (`174 mm` = `493.23 pt`).
pub const FRAME_WIDTH_PT: f64 = A4_WIDTH_PT - MARGIN_LEFT_PT - MARGIN_RIGHT_PT;
/// Bottom y-coordinate (measured from top of page) of the usable body frame (`277 mm`).
pub const BODY_BOTTOM_PT: f64 = A4_HEIGHT_PT - MARGIN_BOTTOM_PT;

pub const COLOR_NAVY: &str = "#1f3a5f";
pub const COLOR_NAVY_DARK: &str = "#152a45";
pub const COLOR_ACCENT: &str = "#2a7ad0";
pub const COLOR_INK: &str = "#1c2430";
pub const COLOR_MUTED: &str = "#5b6675";
pub const COLOR_RULE: &str = "#c9d3de";
pub const COLOR_HEAD_BG: &str = "#e6ecf3";
pub const COLOR_ZEBRA: &str = "#f6f8fb";
pub const COLOR_OK: &str = "#1e8a3c";
pub const COLOR_WARN: &str = "#c47f00";
pub const COLOR_BAD: &str = "#c0392b";

/// 8-bit sRGB colour helper for PDF vector drawing and table styling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const WHITE: Self = Self::new(255, 255, 255);
    pub const NAVY: Self = Self::new(0x1f, 0x3a, 0x5f);
    pub const NAVY_DARK: Self = Self::new(0x15, 0x2a, 0x45);
    pub const ACCENT: Self = Self::new(0x2a, 0x7a, 0xd0);
    pub const INK: Self = Self::new(0x1c, 0x24, 0x30);
    pub const MUTED: Self = Self::new(0x5b, 0x66, 0x75);
    pub const RULE: Self = Self::new(0xc9, 0xd3, 0xde);
    pub const HEAD_BG: Self = Self::new(0xe6, 0xec, 0xf3);
    pub const ZEBRA: Self = Self::new(0xf6, 0xf8, 0xfb);
    pub const OK: Self = Self::new(0x1e, 0x8a, 0x3c);
    pub const WARN: Self = Self::new(0xc4, 0x7f, 0x00);
    pub const BAD: Self = Self::new(0xc0, 0x39, 0x2b);

    #[inline]
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn from_hex(hex: &str) -> Self {
        parse_hex_color(hex).map_or(Self::INK, |c| Self::new(c.r, c.g, c.b))
    }

    #[inline]
    pub fn to_pdf_f32(self) -> (f32, f32, f32) {
        (
            f32::from(self.r) / 255.0,
            f32::from(self.g) / 255.0,
            f32::from(self.b) / 255.0,
        )
    }
}

/// Evaluate Factor of Safety adequacy label and badge colour against `target_fs`
/// (`slipsurface.report.pdf._fs_status`).
pub fn fs_status(fos: f64, target_fs: Option<f64>) -> (&'static str, Rgb) {
    let Some(target) = target_fs.filter(|&t| t > 0.0 && t.is_finite()) else {
        return ("—", Rgb::MUTED);
    };
    if !fos.is_finite() {
        return ("—", Rgb::MUTED);
    }
    if fos >= target {
        ("Adequate", Rgb::OK)
    } else if fos >= 0.95 * target {
        ("Marginal", Rgb::WARN)
    } else {
        ("Inadequate", Rgb::BAD)
    }
}

/// Horizontal text alignment inside a paragraph or table column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Positioned vector/text/image drawing command in top-down A4 page points (`(0, 0)` = top-left).
#[derive(Debug, Clone)]
pub enum DrawOp {
    FillRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        color: Rgb,
    },
    StrokeRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        color: Rgb,
        line_width: f64,
    },
    Line {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        color: Rgb,
        line_width: f64,
        dash: Option<(f64, f64)>,
    },
    FillCircle {
        cx: f64,
        cy: f64,
        r: f64,
        color: Rgb,
    },
    TextLine {
        x: f64,
        baseline_y: f64,
        text: String,
        style: FontStyle,
        size_pt: f64,
        color: Rgb,
    },
    Image {
        image_id: usize,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
}

/// Clickable internal page-jump link (used on Table of Contents rows).
#[derive(Debug, Clone, Copy)]
pub struct LinkRect {
    pub x: f64,
    pub y_top: f64,
    pub w: f64,
    pub h: f64,
    pub target_page: usize,
    pub target_y_top: f64,
}

/// Planned single A4 page prior to final PDF stream serialization.
#[derive(Debug, Clone)]
pub struct PagePlan {
    pub is_cover: bool,
    pub ops: Vec<DrawOp>,
    pub links: Vec<LinkRect>,
}

impl PagePlan {
    pub fn new(is_cover: bool) -> Self {
        Self {
            is_cover,
            ops: Vec::new(),
            links: Vec::new(),
        }
    }
}

/// Recorded section or subsection heading for the Table of Contents and PDF `/Outlines` tree.
#[derive(Debug, Clone)]
pub struct HeadingAnchor {
    pub level: u8,
    pub number: String,
    pub title: String,
    /// 0-based index within the body `FlowBuilder.pages` vector (before prepending Cover + TOC).
    pub body_page_idx: usize,
    pub y_top_pt: f64,
}

impl HeadingAnchor {
    pub fn display_label(&self) -> String {
        if self.number.is_empty() {
            self.title.clone()
        } else if self.number.starts_with("Appendix") {
            format!("{} — {}", self.number, self.title)
        } else {
            format!("{}  {}", self.number, self.title)
        }
    }
}

/// Styled inline text fragment for rich paragraphs.
#[derive(Debug, Clone)]
pub struct TextSpan {
    pub text: String,
    pub style: FontStyle,
    pub color: Rgb,
}

impl TextSpan {
    pub fn regular(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: FontStyle::Regular,
            color: Rgb::INK,
        }
    }

    pub fn bold(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: FontStyle::Bold,
            color: Rgb::INK,
        }
    }

    pub fn semibold(text: impl Into<String>, color: Rgb) -> Self {
        Self {
            text: text.into(),
            style: FontStyle::SemiBold,
            color,
        }
    }

    pub fn colored_bold(text: impl Into<String>, color: Rgb) -> Self {
        Self {
            text: text.into(),
            style: FontStyle::Bold,
            color,
        }
    }

    pub fn muted(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: FontStyle::Regular,
            color: Rgb::MUTED,
        }
    }
}

/// Single table cell with optional font/colour overrides or colour swatch rectangle.
#[derive(Debug, Clone)]
pub struct TableCell {
    pub text: String,
    pub style: Option<FontStyle>,
    pub color: Option<Rgb>,
    pub swatch: Option<Rgb>,
}

impl TableCell {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: None,
            color: None,
            swatch: None,
        }
    }

    pub fn styled(text: impl Into<String>, style: FontStyle, color: Rgb) -> Self {
        Self {
            text: text.into(),
            style: Some(style),
            color: Some(color),
            swatch: None,
        }
    }

    pub fn swatch(color: Rgb) -> Self {
        Self {
            text: String::new(),
            style: None,
            color: None,
            swatch: Some(color),
        }
    }
}

impl<S: Into<String>> From<S> for TableCell {
    fn from(value: S) -> Self {
        Self::plain(value)
    }
}

/// Table body row with optional row-wide bold emphasis or background tint.
#[derive(Debug, Clone)]
pub struct TableRow {
    pub cells: Vec<TableCell>,
    pub bold: bool,
    pub bg: Option<Rgb>,
}

impl TableRow {
    pub fn new(cells: Vec<TableCell>) -> Self {
        Self {
            cells,
            bold: false,
            bg: None,
        }
    }

    pub fn bold(mut self, bold: bool) -> Self {
        self.bold = bold;
        self
    }
}

/// Engineering table definition supporting automatic word-wrapping, zebra striping, and
/// repeating header rows across A4 page breaks.
#[derive(Debug, Clone)]
pub struct TableSpec {
    pub caption: Option<String>,
    pub headers: Vec<String>,
    pub col_widths_pt: Vec<f64>,
    pub alignments: Vec<Align>,
    pub rows: Vec<TableRow>,
    pub font_size_pt: f64,
    pub leading_pt: f64,
    pub pad_x_pt: f64,
    pub pad_y_pt: f64,
}

impl TableSpec {
    pub fn standard(
        caption: Option<String>,
        headers: Vec<String>,
        col_widths_mm: &[f64],
        alignments: Vec<Align>,
        rows: Vec<TableRow>,
    ) -> Self {
        let raw_sum: f64 = col_widths_mm.iter().sum::<f64>().max(1e-6);
        let scale = FRAME_WIDTH_PT / (raw_sum * PT_PER_MM);
        let col_widths_pt = col_widths_mm
            .iter()
            .map(|&w| w * PT_PER_MM * scale)
            .collect();
        Self {
            caption,
            headers,
            col_widths_pt,
            alignments,
            rows,
            font_size_pt: 8.3,
            leading_pt: 10.4,
            pad_x_pt: 5.0,
            pad_y_pt: 3.8,
        }
    }

    /// Compact 14-column table preset used for Appendix A Slice Data (`7.0 pt` font).
    pub fn compact(
        caption: Option<String>,
        headers: Vec<String>,
        col_widths_mm: &[f64],
        alignments: Vec<Align>,
        rows: Vec<TableRow>,
    ) -> Self {
        let mut spec = Self::standard(caption, headers, col_widths_mm, alignments, rows);
        spec.font_size_pt = 7.0;
        spec.leading_pt = 8.8;
        spec.pad_x_pt = 2.6;
        spec.pad_y_pt = 2.6;
        spec
    }
}

/// Flowing multi-page A4 body builder tracking vertical cursor, automatic page breaks,
/// section anchors, and registered embedded PNG figures.
pub struct FlowBuilder {
    pub pages: Vec<PagePlan>,
    pub cursor_y: f64,
    pub headings: Vec<HeadingAnchor>,
}

impl FlowBuilder {
    pub fn new() -> Self {
        Self {
            pages: vec![PagePlan::new(false)],
            cursor_y: MARGIN_TOP_PT,
            headings: Vec::new(),
        }
    }

    #[inline]
    pub fn current_page_idx(&self) -> usize {
        self.pages.len() - 1
    }

    #[inline]
    pub fn current_page_mut(&mut self) -> &mut PagePlan {
        self.pages.last_mut().expect("at least one page")
    }

    #[inline]
    pub fn remaining_height(&self) -> f64 {
        (BODY_BOTTOM_PT - self.cursor_y).max(0.0)
    }

    pub fn new_page(&mut self) {
        // Avoid creating consecutive completely blank body pages.
        if self.current_page_mut().ops.is_empty() && (self.cursor_y - MARGIN_TOP_PT).abs() < 1e-6 {
            return;
        }
        self.pages.push(PagePlan::new(false));
        self.cursor_y = MARGIN_TOP_PT;
    }

    pub fn ensure_space(&mut self, needed_pt: f64) {
        if self.cursor_y + needed_pt > BODY_BOTTOM_PT && self.cursor_y > MARGIN_TOP_PT + 1.0 {
            self.new_page();
        }
    }

    pub fn add_spacer(&mut self, height_pt: f64) {
        self.cursor_y = (self.cursor_y + height_pt).min(BODY_BOTTOM_PT);
    }

    /// Emit a numbered Level-1 section heading (`15 pt` Bold Navy + `1.2 pt` Accent underline rule)
    /// with conditional page break (`min_keep_mm` matching `CondPageBreak(42*mm)` in `pdf.py`).
    pub fn add_h1(&mut self, fonts: &FontSet, number: &str, title: &str, min_keep_pt: f64) {
        self.ensure_space(min_keep_pt);
        if self.cursor_y > MARGIN_TOP_PT + 2.0 {
            self.add_spacer(10.0);
            self.ensure_space(min_keep_pt);
        }

        let anchor_y = self.cursor_y;
        let page_idx = self.current_page_idx();
        self.headings.push(HeadingAnchor {
            level: 1,
            number: number.to_string(),
            title: title.to_string(),
            body_page_idx: page_idx,
            y_top_pt: anchor_y,
        });

        let full = if number.is_empty() {
            title.to_string()
        } else if number.starts_with("Appendix") {
            format!("{number} — {title}")
        } else {
            format!("{number}   {title}")
        };

        let size = 14.5;
        let leading = 18.5;
        let lines = fonts.wrap_text(FontStyle::Bold, &full, size, FRAME_WIDTH_PT);
        let ascent = fonts.face(FontStyle::Bold).ascent_pt(size);
        for line in lines {
            let baseline = self.cursor_y + ascent;
            self.current_page_mut().ops.push(DrawOp::TextLine {
                x: MARGIN_LEFT_PT,
                baseline_y: baseline,
                text: line,
                style: FontStyle::Bold,
                size_pt: size,
                color: Rgb::NAVY,
            });
            self.cursor_y += leading;
        }
        let rule_y = self.cursor_y + 1.5;
        self.current_page_mut().ops.push(DrawOp::Line {
            x1: MARGIN_LEFT_PT,
            y1: rule_y,
            x2: MARGIN_LEFT_PT + FRAME_WIDTH_PT,
            y2: rule_y,
            color: Rgb::ACCENT,
            line_width: 1.2,
            dash: None,
        });
        self.cursor_y = rule_y + 7.5;
    }

    /// Emit a numbered Level-2 subsection heading (`11.5 pt` SemiBold Navy).
    pub fn add_h2(&mut self, fonts: &FontSet, number: &str, title: &str, min_keep_pt: f64) {
        self.ensure_space(min_keep_pt);
        if self.cursor_y > MARGIN_TOP_PT + 2.0 {
            self.add_spacer(6.0);
            self.ensure_space(min_keep_pt);
        }

        let anchor_y = self.cursor_y;
        let page_idx = self.current_page_idx();
        self.headings.push(HeadingAnchor {
            level: 2,
            number: number.to_string(),
            title: title.to_string(),
            body_page_idx: page_idx,
            y_top_pt: anchor_y,
        });

        let full = if number.is_empty() {
            title.to_string()
        } else {
            format!("{number}  {title}")
        };
        let size = 11.5;
        let leading = 15.0;
        let lines = fonts.wrap_text(FontStyle::SemiBold, &full, size, FRAME_WIDTH_PT);
        let ascent = fonts.face(FontStyle::SemiBold).ascent_pt(size);
        for line in lines {
            let baseline = self.cursor_y + ascent;
            self.current_page_mut().ops.push(DrawOp::TextLine {
                x: MARGIN_LEFT_PT,
                baseline_y: baseline,
                text: line,
                style: FontStyle::SemiBold,
                size_pt: size,
                color: Rgb::NAVY,
            });
            self.cursor_y += leading;
        }
        self.cursor_y += 3.0;
    }

    /// Emit a single-style wrapped paragraph with automatic page-break flow.
    pub fn add_paragraph(
        &mut self,
        fonts: &FontSet,
        text: &str,
        style: FontStyle,
        size_pt: f64,
        leading_pt: f64,
        color: Rgb,
        space_after_pt: f64,
    ) {
        let lines = fonts.wrap_text(style, text, size_pt, FRAME_WIDTH_PT);
        let ascent = fonts.face(style).ascent_pt(size_pt);
        for line in lines {
            self.ensure_space(leading_pt);
            if !line.is_empty() {
                let baseline = self.cursor_y + ascent;
                self.current_page_mut().ops.push(DrawOp::TextLine {
                    x: MARGIN_LEFT_PT,
                    baseline_y: baseline,
                    text: line,
                    style,
                    size_pt,
                    color,
                });
            }
            self.cursor_y += leading_pt;
        }
        self.add_spacer(space_after_pt);
    }

    /// Emit a rich multi-span paragraph (e.g. mixed regular, bold, and coloured spans) with greedy
    /// word-level wrapping across spans.
    pub fn add_rich_paragraph(
        &mut self,
        fonts: &FontSet,
        spans: &[TextSpan],
        size_pt: f64,
        leading_pt: f64,
        space_after_pt: f64,
    ) {
        #[derive(Clone)]
        struct WordPiece {
            text: String,
            leading_space: bool,
            style: FontStyle,
            color: Rgb,
        }

        let mut tokens = Vec::new();
        for span in spans {
            if span.text.is_empty() {
                continue;
            }
            let starts_ws = span.text.chars().next().is_some_and(char::is_whitespace);
            let ends_ws = span.text.chars().last().is_some_and(char::is_whitespace);
            let words: Vec<&str> = span.text.split_whitespace().collect();
            if words.is_empty() {
                // Pure whitespace span: attach a space flag to the next token.
                tokens.push(WordPiece {
                    text: String::new(),
                    leading_space: true,
                    style: span.style,
                    color: span.color,
                });
                continue;
            }
            for (idx, w) in words.iter().enumerate() {
                let need_space = if idx == 0 { starts_ws } else { true };
                tokens.push(WordPiece {
                    text: (*w).to_string(),
                    leading_space: need_space,
                    style: span.style,
                    color: span.color,
                });
            }
            if ends_ws {
                tokens.push(WordPiece {
                    text: String::new(),
                    leading_space: true,
                    style: span.style,
                    color: span.color,
                });
            }
        }

        let mut lines: Vec<Vec<(f64, String, FontStyle, Rgb)>> = Vec::new();
        let mut cur_line: Vec<(f64, String, FontStyle, Rgb)> = Vec::new();
        let mut cur_x = 0.0_f64;
        let mut pending_space = false;

        for tok in tokens {
            if tok.text.is_empty() {
                pending_space = true;
                continue;
            }
            let has_space = !cur_line.is_empty() && (tok.leading_space || pending_space);
            pending_space = false;
            let space_w = if has_space {
                fonts.measure_line(tok.style, " ", size_pt)
            } else {
                0.0
            };
            let word_w = fonts.measure_line(tok.style, &tok.text, size_pt);

            if !cur_line.is_empty() && cur_x + space_w + word_w > FRAME_WIDTH_PT {
                lines.push(std::mem::take(&mut cur_line));
                cur_x = 0.0;
                cur_line.push((0.0, tok.text, tok.style, tok.color));
                cur_x += word_w;
            } else {
                cur_x += space_w;
                cur_line.push((cur_x, tok.text, tok.style, tok.color));
                cur_x += word_w;
            }
        }
        if !cur_line.is_empty() {
            lines.push(cur_line);
        }

        let ascent = fonts.face(FontStyle::Regular).ascent_pt(size_pt);
        for line in lines {
            self.ensure_space(leading_pt);
            let baseline = self.cursor_y + ascent;
            for (dx, word, style, color) in line {
                self.current_page_mut().ops.push(DrawOp::TextLine {
                    x: MARGIN_LEFT_PT + dx,
                    baseline_y: baseline,
                    text: word,
                    style,
                    size_pt,
                    color,
                });
            }
            self.cursor_y += leading_pt;
        }
        self.add_spacer(space_after_pt);
    }

    /// Emit a two-column key-value engineering settings table (`label_width_mm` left column in
    /// SemiBold muted/ink, right column word-wrapped values).
    pub fn add_kv_table(
        &mut self,
        fonts: &FontSet,
        caption: Option<String>,
        pairs: &[(String, String)],
        label_width_mm: f64,
    ) {
        if pairs.is_empty() {
            return;
        }
        let val_width_mm = (174.0 - label_width_mm).max(40.0);
        let rows = pairs
            .iter()
            .map(|(k, v)| {
                TableRow::new(vec![
                    TableCell::styled(k.clone(), FontStyle::SemiBold, Rgb::NAVY),
                    TableCell::plain(v.clone()),
                ])
            })
            .collect();
        let spec = TableSpec::standard(
            caption,
            vec!["Parameter".to_string(), "Value".to_string()],
            &[label_width_mm, val_width_mm],
            vec![Align::Left, Align::Left],
            rows,
        );
        self.add_table(fonts, &spec);
    }

    /// Emit a full `TableSpec` with wrapped cells, zebra striping, colour swatches, and automatic
    /// page breaks repeating the header row at the top of each continuation page.
    pub fn add_table(&mut self, fonts: &FontSet, spec: &TableSpec) {
        if spec.headers.is_empty() {
            return;
        }
        let n_cols = spec.headers.len();

        // Pre-wrap header cells.
        let mut wrapped_headers = Vec::with_capacity(n_cols);
        let mut max_head_lines = 1usize;
        for (c, head_text) in spec.headers.iter().enumerate() {
            let w = spec.col_widths_pt.get(c).copied().unwrap_or(40.0);
            let avail = (w - 2.0 * spec.pad_x_pt).max(8.0);
            let lines = fonts.wrap_text(FontStyle::SemiBold, head_text, spec.font_size_pt, avail);
            max_head_lines = max_head_lines.max(lines.len().max(1));
            wrapped_headers.push(lines);
        }
        let header_h = (max_head_lines as f64) * spec.leading_pt + 2.0 * spec.pad_y_pt;

        // Pre-wrap all body rows so we know exact row heights ahead of time.
        struct PreparedCell {
            lines: Vec<String>,
            style: FontStyle,
            color: Rgb,
            swatch: Option<Rgb>,
        }
        struct PreparedRow {
            cells: Vec<PreparedCell>,
            height: f64,
            bg: Option<Rgb>,
        }

        let mut prepared_rows = Vec::with_capacity(spec.rows.len());
        for (r_idx, row) in spec.rows.iter().enumerate() {
            let mut cells = Vec::with_capacity(n_cols);
            let mut max_lines = 1usize;
            for c in 0..n_cols {
                let w = spec.col_widths_pt.get(c).copied().unwrap_or(40.0);
                let avail = (w - 2.0 * spec.pad_x_pt).max(8.0);
                let default_style = if row.bold {
                    FontStyle::SemiBold
                } else {
                    FontStyle::Regular
                };
                if let Some(cell) = row.cells.get(c) {
                    let style = cell.style.unwrap_or(default_style);
                    let color = cell.color.unwrap_or(Rgb::INK);
                    let lines = if cell.swatch.is_some() && cell.text.is_empty() {
                        vec![String::new()]
                    } else {
                        fonts.wrap_text(style, &cell.text, spec.font_size_pt, avail)
                    };
                    max_lines = max_lines.max(lines.len().max(1));
                    cells.push(PreparedCell {
                        lines,
                        style,
                        color,
                        swatch: cell.swatch,
                    });
                } else {
                    cells.push(PreparedCell {
                        lines: vec![String::new()],
                        style: default_style,
                        color: Rgb::INK,
                        swatch: None,
                    });
                }
            }
            let height = (max_lines as f64) * spec.leading_pt + 2.0 * spec.pad_y_pt;
            let bg = row.bg.or_else(|| (r_idx % 2 == 1).then_some(Rgb::ZEBRA));
            prepared_rows.push(PreparedRow { cells, height, bg });
        }

        let first_row_h = prepared_rows.first().map_or(0.0, |r| r.height);
        let caption_h = if spec.caption.is_some() { 15.0 } else { 0.0 };
        self.ensure_space(caption_h + header_h + first_row_h);

        // Emit optional table caption (`Table X — ...`).
        if let Some(cap) = &spec.caption {
            let cap_size = 8.8;
            let cap_lead = 11.5;
            let lines = fonts.wrap_text(FontStyle::SemiBold, cap, cap_size, FRAME_WIDTH_PT);
            let ascent = fonts.face(FontStyle::SemiBold).ascent_pt(cap_size);
            for line in lines {
                let baseline = self.cursor_y + ascent;
                self.current_page_mut().ops.push(DrawOp::TextLine {
                    x: MARGIN_LEFT_PT,
                    baseline_y: baseline,
                    text: line,
                    style: FontStyle::SemiBold,
                    size_pt: cap_size,
                    color: Rgb::NAVY,
                });
                self.cursor_y += cap_lead;
            }
            self.cursor_y += 2.5;
        }

        let total_w: f64 = spec.col_widths_pt.iter().sum();
        let ascent = fonts.face(FontStyle::Regular).ascent_pt(spec.font_size_pt);
        let head_ascent = fonts.face(FontStyle::SemiBold).ascent_pt(spec.font_size_pt);

        let draw_header = |page: &mut PagePlan, y_top: f64| {
            page.ops.push(DrawOp::FillRect {
                x: MARGIN_LEFT_PT,
                y: y_top,
                w: total_w,
                h: header_h,
                color: Rgb::HEAD_BG,
            });
            let mut col_x = MARGIN_LEFT_PT;
            for (c, lines) in wrapped_headers.iter().enumerate() {
                let col_w = spec.col_widths_pt.get(c).copied().unwrap_or(40.0);
                let align = spec.alignments.get(c).copied().unwrap_or(Align::Left);
                let block_h = (lines.len() as f64) * spec.leading_pt;
                let start_y = y_top + 0.5 * (header_h - block_h);
                for (li, line) in lines.iter().enumerate() {
                    if line.is_empty() {
                        continue;
                    }
                    let lw = fonts.measure_line(FontStyle::SemiBold, line, spec.font_size_pt);
                    let tx = match align {
                        Align::Left => col_x + spec.pad_x_pt,
                        Align::Center => col_x + 0.5 * (col_w - lw),
                        Align::Right => col_x + col_w - spec.pad_x_pt - lw,
                    };
                    page.ops.push(DrawOp::TextLine {
                        x: tx,
                        baseline_y: start_y + (li as f64) * spec.leading_pt + head_ascent,
                        text: line.clone(),
                        style: FontStyle::SemiBold,
                        size_pt: spec.font_size_pt,
                        color: Rgb::NAVY_DARK,
                    });
                }
                col_x += col_w;
            }
            page.ops.push(DrawOp::Line {
                x1: MARGIN_LEFT_PT,
                y1: y_top + header_h,
                x2: MARGIN_LEFT_PT + total_w,
                y2: y_top + header_h,
                color: Rgb::NAVY,
                line_width: 0.75,
                dash: None,
            });
        };

        let mut chunk_start_y = self.cursor_y;
        let cy = self.cursor_y;
        draw_header(self.current_page_mut(), cy);
        self.cursor_y += header_h;

        for row in &prepared_rows {
            if self.cursor_y + row.height > BODY_BOTTOM_PT && self.cursor_y > chunk_start_y + header_h + 0.5 {
                // Close outer border of current page's table segment.
                let chunk_h = self.cursor_y - chunk_start_y;
                self.current_page_mut().ops.push(DrawOp::StrokeRect {
                    x: MARGIN_LEFT_PT,
                    y: chunk_start_y,
                    w: total_w,
                    h: chunk_h,
                    color: Rgb::RULE,
                    line_width: 0.5,
                });

                // Advance page and repeat header row.
                self.new_page();
                chunk_start_y = self.cursor_y;
                let cy = self.cursor_y;
                draw_header(self.current_page_mut(), cy);
                self.cursor_y += header_h;
            }

            let row_y = self.cursor_y;
            let page = self.current_page_mut();
            if let Some(bg) = row.bg {
                page.ops.push(DrawOp::FillRect {
                    x: MARGIN_LEFT_PT,
                    y: row_y,
                    w: total_w,
                    h: row.height,
                    color: bg,
                });
            }

            let mut col_x = MARGIN_LEFT_PT;
            for (c, cell) in row.cells.iter().enumerate() {
                let col_w = spec.col_widths_pt.get(c).copied().unwrap_or(40.0);
                let align = spec.alignments.get(c).copied().unwrap_or(Align::Left);

                if let Some(sw) = cell.swatch {
                    let sw_w = (col_w - 2.0 * spec.pad_x_pt).clamp(6.0, 14.0);
                    let sw_h = (row.height - 2.0 * spec.pad_y_pt).clamp(6.0, 10.0);
                    let sx = col_x + 0.5 * (col_w - sw_w);
                    let sy = row_y + 0.5 * (row.height - sw_h);
                    page.ops.push(DrawOp::FillRect {
                        x: sx,
                        y: sy,
                        w: sw_w,
                        h: sw_h,
                        color: sw,
                    });
                    page.ops.push(DrawOp::StrokeRect {
                        x: sx,
                        y: sy,
                        w: sw_w,
                        h: sw_h,
                        color: Rgb::MUTED,
                        line_width: 0.4,
                    });
                }

                let block_h = (cell.lines.len() as f64) * spec.leading_pt;
                let start_y = row_y + 0.5 * (row.height - block_h);
                for (li, line) in cell.lines.iter().enumerate() {
                    if line.is_empty() {
                        continue;
                    }
                    let lw = fonts.measure_line(cell.style, line, spec.font_size_pt);
                    let tx = match align {
                        Align::Left => col_x + spec.pad_x_pt,
                        Align::Center => col_x + 0.5 * (col_w - lw),
                        Align::Right => col_x + col_w - spec.pad_x_pt - lw,
                    };
                    page.ops.push(DrawOp::TextLine {
                        x: tx,
                        baseline_y: start_y + (li as f64) * spec.leading_pt + ascent,
                        text: line.clone(),
                        style: cell.style,
                        size_pt: spec.font_size_pt,
                        color: cell.color,
                    });
                }
                col_x += col_w;
            }

            page.ops.push(DrawOp::Line {
                x1: MARGIN_LEFT_PT,
                y1: row_y + row.height,
                x2: MARGIN_LEFT_PT + total_w,
                y2: row_y + row.height,
                color: Rgb::RULE,
                line_width: 0.3,
                dash: None,
            });
            self.cursor_y += row.height;
        }

        // Final outer border around the ending segment of the table.
        let chunk_h = self.cursor_y - chunk_start_y;
        self.current_page_mut().ops.push(DrawOp::StrokeRect {
            x: MARGIN_LEFT_PT,
            y: chunk_start_y,
            w: total_w,
            h: chunk_h,
            color: Rgb::RULE,
            line_width: 0.5,
        });
        self.add_spacer(8.5);
    }

    /// Place an embedded PNG figure centered inside a framed card + `Figure X — Caption` subtitle,
    /// preserving exact aspect ratio within `(FRAME_WIDTH_PT, max_height_pt)`.
    pub fn add_figure(
        &mut self,
        fonts: &FontSet,
        image_id: usize,
        px_w: u32,
        px_h: u32,
        max_height_pt: f64,
        caption: &str,
    ) {
        let aspect = (px_w.max(1) as f64) / (px_h.max(1) as f64);
        let mut draw_w = FRAME_WIDTH_PT - 4.0;
        let mut draw_h = draw_w / aspect;
        if draw_h > max_height_pt {
            draw_h = max_height_pt;
            draw_w = draw_h * aspect;
        }

        let cap_size = 8.5;
        let cap_lead = 11.0;
        let cap_lines = fonts.wrap_text(FontStyle::Regular, caption, cap_size, FRAME_WIDTH_PT);
        let cap_h = (cap_lines.len() as f64) * cap_lead + 4.0;
        let total_needed = draw_h + 6.0 + cap_h;

        self.ensure_space(total_needed);

        let box_x = MARGIN_LEFT_PT;
        let box_y = self.cursor_y;
        let box_h = draw_h + 4.0;
        let img_x = MARGIN_LEFT_PT + 0.5 * (FRAME_WIDTH_PT - draw_w);
        let img_y = box_y + 2.0;

        let page = self.current_page_mut();
        page.ops.push(DrawOp::FillRect {
            x: box_x,
            y: box_y,
            w: FRAME_WIDTH_PT,
            h: box_h,
            color: Rgb::WHITE,
        });
        page.ops.push(DrawOp::Image {
            image_id,
            x: img_x,
            y: img_y,
            w: draw_w,
            h: draw_h,
        });
        page.ops.push(DrawOp::StrokeRect {
            x: box_x,
            y: box_y,
            w: FRAME_WIDTH_PT,
            h: box_h,
            color: Rgb::RULE,
            line_width: 0.5,
        });
        self.cursor_y += box_h + 3.5;

        let ascent = fonts.face(FontStyle::Regular).ascent_pt(cap_size);
        for line in cap_lines {
            let lw = fonts.measure_line(FontStyle::Regular, &line, cap_size);
            let tx = MARGIN_LEFT_PT + 0.5 * (FRAME_WIDTH_PT - lw);
            let baseline_y = self.cursor_y + ascent;
            self.current_page_mut().ops.push(DrawOp::TextLine {
                x: tx,
                baseline_y,
                text: line,
                style: FontStyle::Regular,
                size_pt: cap_size,
                color: Rgb::MUTED,
            });
            self.cursor_y += cap_lead;
        }
        self.add_spacer(8.0);
    }
}

impl Default for FlowBuilder {
    fn default() -> Self {
        Self::new()
    }
}
