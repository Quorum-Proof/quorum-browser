//! UAX #14 line breaking.

use unicode_linebreak::{linebreaks, BreakOpportunity};

/// Byte offsets where a line may break, with `true` for a forced (mandatory) break.
pub fn break_points(text: &str) -> Vec<(usize, bool)> {
    if text.is_empty() {
        return Vec::new();
    }
    linebreaks(text)
        .map(|(offset, opp)| (offset, opp == BreakOpportunity::Mandatory))
        .collect()
}
