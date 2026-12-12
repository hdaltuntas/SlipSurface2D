//! Bundled Source Sans 3 TrueType font bytes (SIL Open Font License 1.1), glyph metrics,
//! kerning-aware line wrapping, and PDF Type0 / CIDFontType2 `/ToUnicode` CMap generation.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ab_glyph::{Font as _, FontRef, GlyphId as AbGlyphId};

use crate::{ReportError, Result};

pub const SOURCE_SANS_3_REGULAR: &[u8] = include_bytes!("../fonts/SourceSans3-Regular.ttf");
pub const SOURCE_SANS_3_BOLD: &[u8] = include_bytes!("../fonts/SourceSans3-Bold.ttf");
pub const SOURCE_SANS_3_SEMIBOLD: &[u8] = include_bytes!("../fonts/SourceSans3-SemiBold.ttf");
pub const SOURCE_SANS_3_ITALIC: &[u8] = include_bytes!("../fonts/SourceSans3-Italic.ttf");

/// Verify all 4 bundled Source Sans 3 TrueType font faces parse cleanly via `ttf_parser`.
pub fn validate_bundled_fonts() -> Result<()> {
    for (name, bytes) in [
        ("SourceSans3-Regular", SOURCE_SANS_3_REGULAR),
        ("SourceSans3-Bold", SOURCE_SANS_3_BOLD),
        ("SourceSans3-SemiBold", SOURCE_SANS_3_SEMIBOLD),
        ("SourceSans3-Italic", SOURCE_SANS_3_ITALIC),
    ] {
        let face = ttf_parser::Face::parse(bytes, 0)
            .map_err(|e| ReportError::Font(format!("{name}: {e}")))?;
        if face.number_of_glyphs() == 0 {
            return Err(ReportError::Font(format!("{name} has zero glyphs")));
        }
    }
    Ok(())
}

/// Bundled Source Sans 3 weight/style variants used throughout the engineering PDF report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FontStyle {
    Regular,
    SemiBold,
    Bold,
    Italic,
}

impl FontStyle {
    pub const ALL: [Self; 4] = [Self::Regular, Self::SemiBold, Self::Bold, Self::Italic];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Regular => 0,
            Self::SemiBold => 1,
            Self::Bold => 2,
            Self::Italic => 3,
        }
    }

    /// PDF `/Font` resource dictionary key.
    #[inline]
    pub const fn resource_name(self) -> &'static [u8] {
        match self {
            Self::Regular => b"FReg",
            Self::SemiBold => b"FSemi",
            Self::Bold => b"FBold",
            Self::Italic => b"FItal",
        }
    }

    /// PostScript `/BaseFont` name embedded in the PDF Type0 / CIDFontType2 dictionaries.
    #[inline]
    pub const fn base_font_name(self) -> &'static [u8] {
        match self {
            Self::Regular => b"SourceSans3-Regular",
            Self::SemiBold => b"SourceSans3-SemiBold",
            Self::Bold => b"SourceSans3-Bold",
            Self::Italic => b"SourceSans3-Italic",
        }
    }

    #[inline]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Regular => "SourceSans3-Regular",
            Self::SemiBold => "SourceSans3-SemiBold",
            Self::Bold => "SourceSans3-Bold",
            Self::Italic => "SourceSans3-Italic",
        }
    }

    #[inline]
    pub const fn ttf_bytes(self) -> &'static [u8] {
        match self {
            Self::Regular => SOURCE_SANS_3_REGULAR,
            Self::SemiBold => SOURCE_SANS_3_SEMIBOLD,
            Self::Bold => SOURCE_SANS_3_BOLD,
            Self::Italic => SOURCE_SANS_3_ITALIC,
        }
    }
}

/// A segment inside a PDF `TJ` array: either big-endian 2-byte glyph IDs or a kerning adjustment
/// in thousandths of text space (positive moves next glyph left per ISO 32000-1 Table 109).
#[derive(Debug, Clone)]
pub enum TjItem {
    GlyphBytes(Vec<u8>),
    KernThousandths(f32),
}

/// Parsed TrueType font metrics and glyph lookup for one `FontStyle`.
pub struct ParsedFont {
    pub style: FontStyle,
    face: ttf_parser::Face<'static>,
    ab_font: FontRef<'static>,
    pub upem: f64,
    pub ascender_1000: f32,
    pub descender_1000: f32,
    pub cap_height_1000: f32,
    pub bbox_1000: [f32; 4],
    pub italic_angle: f32,
}

impl ParsedFont {
    pub fn load(style: FontStyle) -> Result<Self> {
        let bytes = style.ttf_bytes();
        let name = style.display_name();
        let face = ttf_parser::Face::parse(bytes, 0)
            .map_err(|e| ReportError::Font(format!("{name}: {e}")))?;
        if face.number_of_glyphs() == 0 {
            return Err(ReportError::Font(format!("{name} has zero glyphs")));
        }
        let ab_font = FontRef::try_from_slice(bytes)
            .map_err(|e| ReportError::Font(format!("{name} ab_glyph: {e}")))?;

        let upem = f64::from(face.units_per_em().max(1));
        let scale = (1000.0 / upem) as f32;
        let ascender_1000 = f32::from(face.ascender()) * scale;
        let descender_1000 = f32::from(face.descender()) * scale;
        let cap_height_1000 = face
            .capital_height()
            .map_or(ascender_1000 * 0.72, |c| f32::from(c) * scale);
        let bb = face.global_bounding_box();
        let bbox_1000 = [
            f32::from(bb.x_min) * scale,
            f32::from(bb.y_min) * scale,
            f32::from(bb.x_max) * scale,
            f32::from(bb.y_max) * scale,
        ];
        let italic_angle = face.italic_angle();

        Ok(Self {
            style,
            face,
            ab_font,
            upem,
            ascender_1000,
            descender_1000,
            cap_height_1000,
            bbox_1000,
            italic_angle,
        })
    }

    #[inline]
    pub fn ab_font(&self) -> &FontRef<'static> {
        &self.ab_font
    }

    /// Resolve a Unicode character to a non-zero `(glyph_id, mapped_unicode_char)` in this face,
    /// applying clean typographic fallbacks if a rare symbol is absent from the font's `cmap`.
    pub fn resolve_glyph(&self, ch: char) -> (u16, char, bool) {
        let normalized = match ch {
            '\u{00A0}' | '\t' => ' ',
            other => other,
        };
        if let Some(gid) = self.face.glyph_index(normalized) {
            if gid.0 != 0 {
                return (gid.0, normalized, true);
            }
        }
        let fallbacks: &[char] = match normalized {
            '●' => &['•', '*'],
            '′' => &['\''],
            '″' => &['"'],
            '−' => &['–', '-'],
            '‐' | '‑' | '‒' => &['-'],
            '≤' => &['<'],
            '≥' => &['>'],
            _ => &['?'],
        };
        for &alt in fallbacks {
            if let Some(gid) = self.face.glyph_index(alt) {
                if gid.0 != 0 {
                    return (gid.0, normalized, false);
                }
            }
        }
        (0, normalized, false)
    }

    /// Horizontal glyph advance in `1/1000` em units (matching PDF `/CIDFontType2` `/W` units).
    #[inline]
    pub fn glyph_advance_1000(&self, gid: u16) -> f64 {
        let adv = self
            .face
            .glyph_hor_advance(ttf_parser::GlyphId(gid))
            .unwrap_or((self.upem * 0.5) as u16);
        f64::from(adv) * 1000.0 / self.upem
    }

    /// Horizontal pair kerning in `1/1000` em units (negative tightens spacing).
    #[inline]
    pub fn kern_1000(&self, left_gid: u16, right_gid: u16) -> f64 {
        let k = self
            .ab_font
            .kern_unscaled(AbGlyphId(left_gid), AbGlyphId(right_gid));
        f64::from(k) * 1000.0 / self.upem
    }

    /// Exact rendered width in PDF points (`pt`) for a single-line string at `size_pt`.
    pub fn measure_line(&self, line: &str, size_pt: f64) -> f64 {
        let mut total_1000 = 0.0;
        let mut prev_gid: Option<u16> = None;
        for ch in line.chars() {
            if ch == '\r' || ch == '\n' {
                continue;
            }
            let (gid, _, _) = self.resolve_glyph(ch);
            if let Some(prev) = prev_gid {
                let k = self.kern_1000(prev, gid);
                if k.abs() >= 0.5 {
                    total_1000 += k;
                }
            }
            total_1000 += self.glyph_advance_1000(gid);
            prev_gid = Some(gid);
        }
        (total_1000 * size_pt / 1000.0).max(0.0)
    }

    /// Ascender height above baseline in points at `size_pt`.
    #[inline]
    pub fn ascent_pt(&self, size_pt: f64) -> f64 {
        f64::from(self.ascender_1000) * size_pt / 1000.0
    }

    /// Greedy word & delimiter line wrapper keeping every output line within `max_width_pt`.
    pub fn wrap_text(&self, text: &str, size_pt: f64, max_width_pt: f64) -> Vec<String> {
        let limit = max_width_pt.max(size_pt * 0.8);
        let cleaned = text.replace('\r', "");
        if cleaned.is_empty() {
            return vec![String::new()];
        }

        let mut lines = Vec::new();
        for raw_para in cleaned.split('\n') {
            if raw_para.trim().is_empty() {
                lines.push(String::new());
                continue;
            }
            let mut current = String::new();
            for word in raw_para.split_whitespace() {
                if current.is_empty() {
                    if self.measure_line(word, size_pt) <= limit {
                        current.push_str(word);
                    } else {
                        let mut pieces = self.break_long_token(word, size_pt, limit);
                        if let Some(last) = pieces.pop() {
                            lines.extend(pieces);
                            current = last;
                        }
                    }
                } else {
                    let mut candidate = String::with_capacity(current.len() + 1 + word.len());
                    candidate.push_str(&current);
                    candidate.push(' ');
                    candidate.push_str(word);
                    if self.measure_line(&candidate, size_pt) <= limit {
                        current = candidate;
                    } else {
                        lines.push(current);
                        if self.measure_line(word, size_pt) <= limit {
                            current = word.to_string();
                        } else {
                            let mut pieces = self.break_long_token(word, size_pt, limit);
                            current = pieces.pop().unwrap_or_default();
                            lines.extend(pieces);
                        }
                    }
                }
            }
            if !current.is_empty() {
                lines.push(current);
            }
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        lines
    }

    fn break_long_token(&self, token: &str, size_pt: f64, limit: f64) -> Vec<String> {
        // First split into sub-pieces after natural engineering delimiters (`/`, `-`, `–`, `,`, `;`, `_`).
        let mut sub_tokens = Vec::new();
        let mut buf = String::new();
        for ch in token.chars() {
            buf.push(ch);
            if matches!(ch, '/' | '-' | '–' | '—' | ',' | ';' | '_' | '·') {
                sub_tokens.push(std::mem::take(&mut buf));
            }
        }
        if !buf.is_empty() {
            sub_tokens.push(buf);
        }

        let mut out = Vec::new();
        let mut cur = String::new();
        for piece in sub_tokens {
            let candidate = if cur.is_empty() {
                piece.clone()
            } else {
                format!("{cur}{piece}")
            };
            if self.measure_line(&candidate, size_pt) <= limit {
                cur = candidate;
            } else {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                if self.measure_line(&piece, size_pt) <= limit {
                    cur = piece;
                } else {
                    // Hard character-level break for arbitrarily long unbroken strings.
                    for ch in piece.chars() {
                        let mut next = cur.clone();
                        next.push(ch);
                        if !cur.is_empty() && self.measure_line(&next, size_pt) > limit {
                            out.push(std::mem::take(&mut cur));
                            cur.push(ch);
                        } else {
                            cur = next;
                        }
                    }
                }
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        out
    }
}

/// Collection of all 4 bundled Source Sans 3 faces + per-face used-glyph tracking for PDF embedding.
pub struct FontSet {
    faces: [ParsedFont; 4],
    /// Per-font map of `glyph_id -> (unicode_char, is_direct_cmap_hit)`.
    used_glyphs: [BTreeMap<u16, (char, bool)>; 4],
}

impl FontSet {
    pub fn load() -> Result<Self> {
        Ok(Self {
            faces: [
                ParsedFont::load(FontStyle::Regular)?,
                ParsedFont::load(FontStyle::SemiBold)?,
                ParsedFont::load(FontStyle::Bold)?,
                ParsedFont::load(FontStyle::Italic)?,
            ],
            used_glyphs: [
                BTreeMap::new(),
                BTreeMap::new(),
                BTreeMap::new(),
                BTreeMap::new(),
            ],
        })
    }

    #[inline]
    pub fn face(&self, style: FontStyle) -> &ParsedFont {
        &self.faces[style.index()]
    }

    #[inline]
    pub fn measure_line(&self, style: FontStyle, text: &str, size_pt: f64) -> f64 {
        self.face(style).measure_line(text, size_pt)
    }

    #[inline]
    pub fn wrap_text(
        &self,
        style: FontStyle,
        text: &str,
        size_pt: f64,
        max_width_pt: f64,
    ) -> Vec<String> {
        self.face(style).wrap_text(text, size_pt, max_width_pt)
    }

    /// Encode a single-line string into kerning-aware `TJ` items while recording used glyph IDs
    /// for `/W` and `/ToUnicode`.
    pub fn encode_tj(&mut self, style: FontStyle, line: &str) -> Vec<TjItem> {
        let idx = style.index();
        let face = &self.faces[idx];
        let used = &mut self.used_glyphs[idx];

        let mut items = Vec::new();
        let mut current_bytes = Vec::with_capacity(line.len() * 2);
        let mut prev_gid: Option<u16> = None;

        for ch in line.chars() {
            if ch == '\r' || ch == '\n' {
                continue;
            }
            let (gid, mapped_ch, is_direct) = face.resolve_glyph(ch);
            match used.get(&gid) {
                None => {
                    used.insert(gid, (mapped_ch, is_direct));
                }
                Some(&(_, existing_direct)) if !existing_direct && is_direct => {
                    used.insert(gid, (mapped_ch, true));
                }
                _ => {}
            }

            if let Some(prev) = prev_gid {
                let k = face.kern_1000(prev, gid);
                if k.abs() >= 0.5 {
                    if !current_bytes.is_empty() {
                        items.push(TjItem::GlyphBytes(std::mem::take(&mut current_bytes)));
                    }
                    // PDF TJ positive adjustment subtracts from horizontal advance.
                    items.push(TjItem::KernThousandths((-k) as f32));
                }
            }
            current_bytes.extend_from_slice(&gid.to_be_bytes());
            prev_gid = Some(gid);
        }

        if !current_bytes.is_empty() {
            items.push(TjItem::GlyphBytes(current_bytes));
        }
        items
    }

    #[inline]
    pub fn is_style_used(&self, style: FontStyle) -> bool {
        !self.used_glyphs[style.index()].is_empty()
    }

    /// Sorted `(gid, advance_width_1000)` pairs for the `/CIDFontType2` `/W` array.
    pub fn used_widths(&self, style: FontStyle) -> Vec<(u16, f32)> {
        let idx = style.index();
        let face = &self.faces[idx];
        self.used_glyphs[idx]
            .keys()
            .map(|&gid| (gid, face.glyph_advance_1000(gid) as f32))
            .collect()
    }

    /// Build an Adobe `/ToUnicode` CMap stream mapping every used 2-byte `GlyphId` to UTF-16BE.
    pub fn build_tounicode_cmap(&self, style: FontStyle) -> Vec<u8> {
        let entries: Vec<(u16, char)> = self.used_glyphs[style.index()]
            .iter()
            .filter(|&(&gid, _)| gid != 0)
            .map(|(&gid, &(ch, _))| (gid, ch))
            .collect();

        let mut cmap = String::with_capacity(512 + entries.len() * 24);
        cmap.push_str("/CIDInit /ProcSet findresource begin\n");
        cmap.push_str("12 dict begin\n");
        cmap.push_str("begincmap\n");
        cmap.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
        cmap.push_str("/CMapName /Adobe-Identity-UCS def\n");
        cmap.push_str("/CMapType 2 def\n");
        cmap.push_str("1 begincodespacerange\n");
        cmap.push_str("<0000> <FFFF>\n");
        cmap.push_str("endcodespacerange\n");

        // Adobe CMap specification restricts each `beginbfchar` block to <= 100 entries.
        let mut utf16_buf = [0_u16; 2];
        for chunk in entries.chunks(100) {
            let _ = writeln!(cmap, "{} beginbfchar", chunk.len());
            for &(gid, ch) in chunk {
                let encoded = ch.encode_utf16(&mut utf16_buf);
                if encoded.len() == 1 {
                    let _ = writeln!(cmap, "<{:04X}> <{:04X}>", gid, encoded[0]);
                } else {
                    let _ = writeln!(
                        cmap,
                        "<{:04X}> <{:04X}{:04X}>",
                        gid, encoded[0], encoded[1]
                    );
                }
            }
            cmap.push_str("endbfchar\n");
        }

        cmap.push_str("endcmap\n");
        cmap.push_str("CMapName currentdict /CMap defineresource pop\n");
        cmap.push_str("end\n");
        cmap.push_str("end\n");
        cmap.into_bytes()
    }
}

/// Encode a PDF `text string` (for `/Info` metadata and `/Outlines` bookmark titles):
/// pure ASCII stays compact 1-byte ASCII, while non-ASCII strings (Turkish, Greek, math symbols)
/// are encoded with the ISO 32000-1 §7.9.2.2 UTF-16BE BOM (`0xFE, 0xFF`).
pub fn pdf_text_string_bytes(text: &str) -> Vec<u8> {
    if text.is_ascii() {
        text.as_bytes().to_vec()
    } else {
        let mut out = Vec::with_capacity(2 + text.len() * 2);
        out.push(0xFE);
        out.push(0xFF);
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_be_bytes());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_source_sans_3_fonts_parse_with_turkish_and_math_glyphs() {
        validate_bundled_fonts().expect("all 4 Source Sans 3 TTFs parse");
        let fonts = FontSet::load().expect("FontSet loads");
        let required_chars = [
            'A', 'ş', 'ğ', 'ı', 'İ', 'ö', 'ü', 'ç', 'Ş', 'Ğ', 'Ö', 'Ü', 'Ç', 'σ', '′', 'φ', 'γ',
            'λ', 'α', 'τ', '°', '±', '≤', '≥', '²', '³', '•', '—', '–', '×', '−',
        ];
        for style in FontStyle::ALL {
            let face = fonts.face(style);
            for ch in required_chars {
                let (gid, _, _) = face.resolve_glyph(ch);
                assert!(
                    gid != 0,
                    "{} failed to resolve non-zero glyph for '{ch}' (U+{:04X})",
                    style.display_name(),
                    ch as u32
                );
            }
        }
        // Also verify `'●'` resolves cleanly (either direct or bullet fallback).
        let (bullet_gid, mapped, _) = fonts.face(FontStyle::Bold).resolve_glyph('●');
        assert!(bullet_gid != 0);
        assert_eq!(mapped, '●');
    }

    #[test]
    fn text_wrapping_and_tounicode_cmap_cover_turkish_and_symbols() {
        let mut fonts = FontSet::load().unwrap();
        let sample =
            "İTÜ Doğrulama — Hasan Deniz Altuntaş — Şev Stabilitesi Analizi: σ′v = 125.4 kPa, φ′ = 32°, γsat = 20.5 kN/m³";
        let wrapped = fonts.wrap_text(FontStyle::Regular, sample, 9.5, 140.0);
        assert!(wrapped.len() >= 3);
        for line in &wrapped {
            let w = fonts.measure_line(FontStyle::Regular, line, 9.5);
            assert!(w <= 140.0 + 1e-6, "line '{line}' width {w} > 140.0");
            let items = fonts.encode_tj(FontStyle::Regular, line);
            assert!(!items.is_empty());
        }
        let cmap = String::from_utf8(fonts.build_tounicode_cmap(FontStyle::Regular)).unwrap();
        assert!(cmap.contains("beginbfchar"));
        assert!(cmap.contains("<015F>")); // 'ş' U+015F
        assert!(cmap.contains("<0130>")); // 'İ' U+0130
        assert!(cmap.contains("<2032>")); // '′' U+2032
        assert!(cmap.contains("<03C6>")); // 'φ' U+03C6
    }
}
