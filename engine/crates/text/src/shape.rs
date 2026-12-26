//! Text shaping via `unicode-bidi` + `harfrust`: per-character font fallback,
//! clusters, kerning, ligatures, letter/word spacing, variable fonts, and RTL runs.

use crate::catalog::{is_default_emoji_presentation, Catalog, FontInstance, LoadedFace};
use crate::{Glyph, ShapedText};
use anvil_types::FontSpec;
use harfrust::{Buffer, BufferFlags, Direction, Feature, ShapeOptions, ShaperFont, Tag};
use std::cell::RefCell;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use unicode_bidi::{BidiInfo, Level};

thread_local! {
    static SHAPE_BUF: RefCell<Buffer> = RefCell::new(Buffer::new());
}

const MAX_FONT_SIZE: f32 = 4096.0;
const TAG_LIGA: Tag = Tag::new(b"liga");
const TAG_CLIG: Tag = Tag::new(b"clig");
const TAG_DLIG: Tag = Tag::new(b"dlig");

pub(crate) fn shape_text(
    catalog: &Catalog,
    text: &str,
    font: &FontSpec,
    rtl: bool,
) -> ShapedText {
    let size = sanitize_size(font.size);
    let letter_spacing = sanitize_spacing(font.letter_spacing);
    let word_spacing = sanitize_spacing(font.word_spacing);

    let primary_chain = catalog.resolve_primary_chain(font);
    let primary_metrics = primary_chain
        .first()
        .map(|(_, lf)| lf.metrics.scaled(size))
        .unwrap_or((size * 0.8, size * 0.2, 0.0));

    let mut ascent = primary_metrics.0;
    let mut descent = primary_metrics.1;
    let mut line_gap = primary_metrics.2;
    let mut max_above = ascent + line_gap * 0.5;
    let mut max_below = descent + line_gap * 0.5;

    if text.is_empty() || size <= 0.0 {
        return ShapedText {
            glyphs: Vec::new(),
            width: 0.0,
            ascent,
            descent,
            line_gap,
        };
    }

    let mut glyphs = Vec::new();
    let mut pen_x: f32 = 0.0;

    // Disable optional ligatures when letter-spacing is non-zero (CSS Text Level 3).
    let no_liga_features = [
        Feature::new(TAG_LIGA, 0, ..),
        Feature::new(TAG_CLIG, 0, ..),
        Feature::new(TAG_DLIG, 0, ..),
    ];
    let features: &[Feature] = if letter_spacing != 0.0 {
        &no_liga_features
    } else {
        &[]
    };

    // Fast path: pure ASCII in LTR has a single LTR run (skip unicode-bidi and per-char itemization when covered).
    if !rtl && text.is_ascii() {
        if let Some((first_inst, first_loaded)) = primary_chain.first() {
            if first_loaded.covers_ascii_run(text) {
                let sub = SubRun {
                    start: 0,
                    end: text.len(),
                    instance: first_inst.clone(),
                    loaded: Some(first_loaded.clone()),
                };
                shape_sub_run(
                    catalog,
                    text,
                    &sub,
                    false,
                    size,
                    letter_spacing,
                    word_spacing,
                    features,
                    &mut pen_x,
                    &mut glyphs,
                    &mut ascent,
                    &mut descent,
                    &mut max_above,
                    &mut max_below,
                );
                line_gap = ((max_above + max_below) - (ascent + descent)).max(0.0).round();
                return ShapedText {
                    glyphs,
                    width: pen_x.max(0.0),
                    ascent,
                    descent,
                    line_gap,
                };
            }
        }
        let sub_runs = itemize_run(catalog, text, 0, text.len(), font, &primary_chain);
        for sub in sub_runs {
            shape_sub_run(
                catalog,
                text,
                &sub,
                false,
                size,
                letter_spacing,
                word_spacing,
                features,
                &mut pen_x,
                &mut glyphs,
                &mut ascent,
                &mut descent,
                &mut max_above,
                &mut max_below,
            );
        }
        line_gap = ((max_above + max_below) - (ascent + descent)).max(0.0).round();
        return ShapedText {
            glyphs,
            width: pen_x.max(0.0),
            ascent,
            descent,
            line_gap,
        };
    }

    let base_level = if rtl { Level::rtl() } else { Level::ltr() };
    let bidi = BidiInfo::new(text, Some(base_level));

    for para in &bidi.paragraphs {
        let line_range = para.range.clone();
        let (_, runs) = bidi.visual_runs(para, line_range);

        for run_range in runs {
            let run_slice = &text[run_range.clone()];
            if run_slice.is_empty() {
                continue;
            }
            let level = bidi.levels[run_range.start];
            let run_is_rtl = level.is_rtl();

            let mut sub_runs = itemize_run(
                catalog,
                text,
                run_range.start,
                run_range.end,
                font,
                &primary_chain,
            );

            // Within a visual RTL run, later logical sub-runs appear visually to the left.
            if run_is_rtl {
                sub_runs.reverse();
            }

            for sub in sub_runs {
                shape_sub_run(
                    catalog,
                    text,
                    &sub,
                    run_is_rtl,
                    size,
                    letter_spacing,
                    word_spacing,
                    features,
                    &mut pen_x,
                    &mut glyphs,
                    &mut ascent,
                    &mut descent,
                    &mut max_above,
                    &mut max_below,
                );
            }
        }
    }

    line_gap = ((max_above + max_below) - (ascent + descent)).max(0.0).round();
    ShapedText {
        glyphs,
        width: pen_x.max(0.0),
        ascent,
        descent,
        line_gap,
    }
}

struct SubRun {
    start: usize,
    end: usize,
    instance: FontInstance,
    loaded: Option<Arc<LoadedFace>>,
}

/// Splits a bidi run into contiguous sub-runs sharing a resolved `FontInstance`,
/// keeping combining marks and emoji ZWJ/variation-selector sequences glued together.
fn itemize_run(
    catalog: &Catalog,
    full_text: &str,
    start: usize,
    end: usize,
    spec: &FontSpec,
    primary_chain: &[(FontInstance, Arc<LoadedFace>)],
) -> Vec<SubRun> {
    let slice = &full_text[start..end];
    let chars: Vec<(usize, char)> = slice
        .char_indices()
        .map(|(rel, ch)| (start + rel, ch))
        .collect();
    let mut sub_runs: Vec<SubRun> = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        let cluster_start = chars[i].0;
        let base_ch = chars[i].1;
        let mut j = i + 1;
        let mut has_vs16 = false;
        let mut has_vs15 = false;

        // Keep emoji ZWJ sequences, regional indicator pairs, skin tones, and combining marks in one unit.
        while j < chars.len() {
            let next_ch = chars[j].1;
            if next_ch == '\u{FE0F}' {
                has_vs16 = true;
                j += 1;
            } else if next_ch == '\u{FE0E}' {
                has_vs15 = true;
                j += 1;
            } else if next_ch == '\u{200D}' {
                // ZWJ binds the following character into the same emoji/script sequence.
                j += 1;
                if j < chars.len() {
                    j += 1;
                }
            } else if is_combining_or_modifier(next_ch)
                || (is_regional_indicator(base_ch) && is_regional_indicator(next_ch) && j == i + 1)
            {
                j += 1;
            } else {
                break;
            }
        }

        let cluster_end = if j < chars.len() { chars[j].0 } else { end };

        let inst = if is_ignorable_or_control(base_ch) {
            // Keep control/ignorable characters on the current run's font to avoid spurious splits.
            sub_runs
                .last()
                .map(|r| r.instance.clone())
                .or_else(|| primary_chain.first().map(|(i, _)| i.clone()))
                .unwrap_or_else(|| catalog.resolve_for_char(' ', false, false, spec, primary_chain))
        } else {
            let prefer_emoji = has_vs16 || (!has_vs15 && is_default_emoji_presentation(base_ch as u32));
            let prefer_text = has_vs15;
            catalog.resolve_for_char(base_ch, prefer_emoji, prefer_text, spec, primary_chain)
        };

        if let Some(last) = sub_runs.last_mut() {
            if last.instance.id == inst.id && last.end == cluster_start {
                last.end = cluster_end;
                i = j;
                continue;
            }
        }
        let loaded = primary_chain
            .iter()
            .find(|(pi, _)| pi.face_id == inst.face_id)
            .map(|(_, lf)| lf.clone());
        sub_runs.push(SubRun {
            start: cluster_start,
            end: cluster_end,
            instance: inst,
            loaded,
        });
        i = j;
    }

    sub_runs
}

#[allow(clippy::too_many_arguments)]
fn shape_sub_run(
    catalog: &Catalog,
    full_text: &str,
    sub: &SubRun,
    is_rtl: bool,
    size: f32,
    letter_spacing: f32,
    word_spacing: f32,
    features: &[Feature],
    pen_x: &mut f32,
    out: &mut Vec<Glyph>,
    ascent: &mut f32,
    descent: &mut f32,
    max_above: &mut f32,
    max_below: &mut f32,
) {
    let Some((loaded, model)) = (if sub.instance.variations.is_empty() {
        sub.loaded
            .as_ref()
            .map(|lf| (lf.clone(), lf.model.clone()))
            .or_else(|| catalog.model_for_instance(&sub.instance))
    } else {
        catalog.model_for_instance(&sub.instance)
    }) else {
        return;
    };

    let (fa, fd, fg) = loaded.metrics.scaled(size);
    if fa > *ascent {
        *ascent = fa;
    }
    if fd > *descent {
        *descent = fd;
    }
    let above = fa + fg * 0.5;
    let below = fd + fg * 0.5;
    if above > *max_above {
        *max_above = above;
    }
    if below > *max_below {
        *max_below = below;
    }

    let upem = loaded.metrics.upem.max(1.0);
    let scale = size / upem;

    let mut buffer = SHAPE_BUF.with(|b| std::mem::replace(&mut *b.borrow_mut(), Buffer::new()));
    buffer.clear();
    let mut pushed_any = false;
    for (rel, ch) in full_text[sub.start..sub.end].char_indices() {
        if ch == '\n' || ch == '\r' {
            continue;
        }
        buffer.push(ch as u32, (sub.start + rel) as u32);
        pushed_any = true;
    }
    if !pushed_any {
        SHAPE_BUF.with(|b| *b.borrow_mut() = buffer);
        return;
    }

    let mut flags = BufferFlags::REMOVE_DEFAULT_IGNORABLES;
    if sub.start == 0 {
        flags |= BufferFlags::BEGINNING_OF_TEXT;
    }
    if sub.end == full_text.len() {
        flags |= BufferFlags::END_OF_TEXT;
    }
    buffer.set_flags(flags);
    buffer.set_direction(if is_rtl {
        Direction::RightToLeft
    } else {
        Direction::LeftToRight
    });
    buffer.guess_segment_properties();

    let no_liga = !features.is_empty();
    let plan = catalog.get_or_build_shape_plan(
        sub.instance.id,
        &model,
        buffer.direction(),
        buffer.script(),
        buffer.language(),
        features,
        no_liga,
    );

    let shaped_ok = panic::catch_unwind(AssertUnwindSafe(|| {
        let shaper_font = ShaperFont::new(&model);
        let options = ShapeOptions::new()
            .plan(Some(&plan))
            .features(features)
            .point_size(Some(size));
        harfrust::shape(&shaper_font, &mut buffer, options).is_ok()
    }))
    .unwrap_or(false);

    if !shaped_ok {
        SHAPE_BUF.with(|b| *b.borrow_mut() = buffer);
        return;
    }

    let infos = buffer.glyph_infos();
    let positions = buffer.glyph_positions();
    let mut last_letter_spaced_cluster: Option<u32> = None;
    let mut last_word_spaced_cluster: Option<u32> = None;

    for (info, pos) in infos.iter().zip(positions.iter()) {
        let gid = u16::try_from(info.glyph_id).unwrap_or(0);
        let x_offset = pos.x_offset as f32 * scale;
        let y_offset = pos.y_offset as f32 * scale;
        let mut advance = pos.x_advance as f32 * scale;

        if sub.instance.synth_bold && advance > 0.0 {
            advance += size / 48.0;
        }

        // Apply letter-spacing once per typographic cluster on its advancing glyph
        // (works in both LTR and RTL where zero-advance marks can precede the base).
        if letter_spacing != 0.0 && advance > 0.0 && last_letter_spaced_cluster != Some(info.cluster)
        {
            advance += letter_spacing;
            last_letter_spaced_cluster = Some(info.cluster);
        }

        // Apply word-spacing once to word separator spaces (U+0020 and U+00A0).
        if word_spacing != 0.0 && last_word_spaced_cluster != Some(info.cluster) {
            if let Some(ch) = full_text
                .get(info.cluster as usize..)
                .and_then(|s| s.chars().next())
            {
                if ch == ' ' || ch == '\u{00A0}' {
                    advance += word_spacing;
                    last_word_spaced_cluster = Some(info.cluster);
                }
            }
        }

        out.push(Glyph {
            font: sub.instance.id,
            id: gid,
            x: *pen_x + x_offset,
            // Screen Y points down; HarfBuzz y_offset points up.
            y: -y_offset,
            advance,
            cluster: info.cluster,
        });
        *pen_x += advance;
    }
    SHAPE_BUF.with(|b| *b.borrow_mut() = buffer);
}

fn sanitize_size(size: f32) -> f32 {
    if !size.is_finite() || size <= 0.0 {
        0.0
    } else {
        size.min(MAX_FONT_SIZE)
    }
}

fn sanitize_spacing(v: f32) -> f32 {
    if !v.is_finite() {
        0.0
    } else {
        v.clamp(-MAX_FONT_SIZE, MAX_FONT_SIZE)
    }
}

fn is_combining_or_modifier(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x0E31
            | 0x0E34..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
            | 0x1F3FB..=0x1F3FF
            | 0xE0020..=0xE007F
    )
}

fn is_regional_indicator(ch: char) -> bool {
    matches!(ch as u32, 0x1F1E6..=0x1F1FF)
}

fn is_ignorable_or_control(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch as u32,
            0x00AD | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFEFF
        )
}
