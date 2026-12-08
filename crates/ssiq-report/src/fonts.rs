//! Bundled Source Sans 3 TrueType font bytes (SIL Open Font License 1.1) shared by PDF generation
//! and the `egui` desktop UI.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_source_sans_3_fonts_parse_with_turkish_and_math_glyphs() {
        validate_bundled_fonts().expect("all 4 Source Sans 3 TTFs parse");
        let reg = ttf_parser::Face::parse(SOURCE_SANS_3_REGULAR, 0).unwrap();
        for ch in ['A', 'ş', 'ğ', 'ı', 'İ', 'ö', 'ü', 'ç', 'φ', 'σ', 'τ', 'γ', '±'] {
            assert!(
                reg.glyph_index(ch).is_some(),
                "SourceSans3-Regular missing glyph for '{ch}'"
            );
        }
    }
}
