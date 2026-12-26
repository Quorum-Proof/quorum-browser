//! Text measurement seam, so layout can be tested without real fonts.
use anvil_text::{Fonts, Glyph, ShapedText};
use anvil_types::FontSpec;

/// Shapes text and finds line break opportunities for layout.
pub trait TextMeasure: Sync {
    fn shape(&self, text: &str, font: &FontSpec, rtl: bool) -> ShapedText;
    /// Byte offsets where a line may break, true for a forced break.
    fn break_points(&self, text: &str) -> Vec<(usize, bool)> { anvil_text::break_points(text) }
}

/// The real thing: shaping and breaking from `anvil-text`.
pub struct FontsMeasure<'a>(pub &'a Fonts);
impl TextMeasure for FontsMeasure<'_> {
    fn shape(&self, text: &str, font: &FontSpec, rtl: bool) -> ShapedText { self.0.shape(text, font, rtl) }
}

/// Every character is half an em wide, ascent 0.8em, descent 0.2em. Breaks after spaces,
/// around U+FFFC and forced after newlines. For tests that must not depend on glyph widths.
pub struct MonoMeasure;
impl TextMeasure for MonoMeasure {
    fn shape(&self, text: &str, font: &FontSpec, _rtl: bool) -> ShapedText {
        let adv = font.size * 0.5;
        let glyphs: Vec<Glyph> = text.char_indices().enumerate()
            .map(|(i, (b, c))| Glyph { font: 0, id: c as u32 as u16, x: i as f32 * adv, y: 0.0, advance: adv, cluster: b as u32 })
            .collect();
        ShapedText { width: glyphs.len() as f32 * adv, glyphs, ascent: font.size * 0.8, descent: font.size * 0.2, line_gap: 0.0 }
    }
    fn break_points(&self, text: &str) -> Vec<(usize, bool)> {
        let mut out = vec![];
        let mut prev: Option<char> = None;
        for (i, c) in text.char_indices() {
            if let Some(p) = prev {
                if p == '\n' { out.push((i, true)) }
                else if (p == ' ' && c != ' ') || p == '\u{FFFC}' || c == '\u{FFFC}' { out.push((i, false)) }
            }
            prev = Some(c);
        }
        match prev { Some('\n') => out.push((text.len(), true)), Some(_) => out.push((text.len(), false)), None => {} }
        out
    }
}
