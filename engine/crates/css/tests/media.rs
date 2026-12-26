use anvil_css::media_matches;
use anvil_types::Viewport;

fn vp(w: f32, h: f32, scale: f32) -> Viewport {
    Viewport { width: w, height: h, scale }
}

// =========================================================================
// 1. Media types, empty, modifiers, comma lists
// =========================================================================

#[test]
fn empty_query_matches_all() {
    assert!(media_matches("", vp(1280.0, 720.0, 1.0)));
}

#[test]
fn whitespace_and_comment_only_match_all() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("   \t\n ", v));
    assert!(media_matches("/* comment */", v));
}

#[test]
fn media_type_all_and_screen() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("all", v));
    assert!(media_matches("ALL", v));
    assert!(media_matches("screen", v));
    assert!(media_matches("Screen", v));
}

#[test]
fn media_type_print_speech_unknown_false() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(!media_matches("print", v));
    assert!(!media_matches("speech", v));
    assert!(!media_matches("tty", v));
    assert!(!media_matches("projector", v));
}

#[test]
fn modifier_only_before_media_type() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("only screen", v));
    assert!(media_matches("ONLY all", v));
    assert!(!media_matches("only print", v));
    // `only` is invalid directly before a feature condition
    assert!(!media_matches("only (min-width: 100px)", v));
}

#[test]
fn modifier_not_on_media_type() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("not print", v));
    assert!(media_matches("not unknown", v));
    assert!(!media_matches("not screen", v));
    assert!(!media_matches("not all", v));
}

#[test]
fn modifier_not_negates_entire_query_not_just_type() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("not screen and (max-width: 500px)", v));
    assert!(!media_matches("not screen and (min-width: 500px)", v));
    assert!(media_matches("not print and (min-width: 500px)", v));
}

#[test]
fn reserved_keywords_rejected_as_media_types() {
    let v = vp(1280.0, 720.0, 1.0);
    for kw in ["only", "not", "and", "or", "layer", "not only"] {
        assert!(!media_matches(kw, v), "{kw}");
    }
}

#[test]
fn comma_list_logical_or() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("print, screen", v));
    assert!(media_matches("print, (min-width: 1000px)", v));
    assert!(!media_matches("print, (max-width: 500px)", v));
}

#[test]
fn comma_list_error_isolation() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("not screen and (broken), screen", v));
    assert!(media_matches("???, (min-width: 600px)", v));
    assert!(media_matches("not screen and ), screen", v));
    // Unclosed `(` swallows `, screen` inside the broken block per CSS Syntax 3
    assert!(!media_matches("not screen and (broken, screen", v));
    assert!(!media_matches(", print", v));
    assert!(media_matches("screen, ", v));
}

// =========================================================================
// 2. Width, height & length units
// =========================================================================

#[test]
fn width_min_max_exact() {
    let v = vp(800.0, 600.0, 1.0);
    assert!(media_matches("(min-width: 800px)", v));
    assert!(!media_matches("(min-width: 801px)", v));
    assert!(media_matches("(max-width: 800px)", v));
    assert!(!media_matches("(max-width: 799px)", v));
    assert!(media_matches("(width: 800px)", v));
    assert!(!media_matches("(width: 801px)", v));
}

#[test]
fn height_min_max_exact() {
    let v = vp(800.0, 600.0, 1.0);
    assert!(media_matches("(min-height: 600px)", v));
    assert!(!media_matches("(min-height: 601px)", v));
    assert!(media_matches("(max-height: 600px)", v));
    assert!(!media_matches("(max-height: 599px)", v));
    assert!(media_matches("(height: 600px)", v));
}

#[test]
fn width_and_height_boolean_context() {
    assert!(media_matches("(width)", vp(800.0, 600.0, 1.0)));
    assert!(media_matches("(height)", vp(800.0, 600.0, 1.0)));
    assert!(!media_matches("(width)", vp(0.0, 600.0, 1.0)));
    assert!(!media_matches("(height)", vp(800.0, 0.0, 1.0)));
}

#[test]
fn length_unit_zero_em_rem() {
    let v = vp(960.0, 480.0, 1.0);
    assert!(media_matches("(min-width: 0)", v));
    assert!(!media_matches("(max-width: 0)", v));
    assert!(media_matches("(width: 60em)", v));
    assert!(media_matches("(width: 60rem)", v));
    assert!(media_matches("(min-width: 59.5em)", v));
    assert!(!media_matches("(min-width: 60.5em)", v));
}

#[test]
fn length_units_physical_in_cm_mm_pt_pc() {
    let v = vp(960.0, 480.0, 1.0);
    assert!(media_matches("(width: 10in)", v));
    assert!(media_matches("(height: 5in)", v));
    assert!(media_matches("(width: 720pt)", v));
    assert!(media_matches("(width: 60pc)", v));
    assert!(media_matches("(width: 25.4cm)", v));
    assert!(media_matches("(width: 254mm)", v));
    // Non-zero unitless number is invalid for length
    assert!(!media_matches("(min-width: 100)", v));
}

// =========================================================================
// 3. Range syntax
// =========================================================================

#[test]
fn range_width_single_comparison() {
    let v = vp(800.0, 600.0, 1.0);
    assert!(media_matches("(width >= 800px)", v));
    assert!(!media_matches("(width > 800px)", v));
    assert!(media_matches("(width > 799px)", v));
    assert!(media_matches("(width <= 800px)", v));
    assert!(!media_matches("(width < 800px)", v));
    assert!(media_matches("(width < 801px)", v));
    assert!(media_matches("(width = 800px)", v));
}

#[test]
fn range_width_reversed_comparison() {
    let v = vp(800.0, 600.0, 1.0);
    assert!(media_matches("(800px <= width)", v));
    assert!(!media_matches("(800px < width)", v));
    assert!(media_matches("(900px > width)", v));
    assert!(media_matches("(800px >= width)", v));
    assert!(media_matches("(800px = width)", v));
}

#[test]
fn range_double_interval_ascending_and_descending() {
    let v = vp(800.0, 600.0, 1.0);
    assert!(media_matches("(400px <= width <= 800px)", v));
    assert!(!media_matches("(400px <= width < 800px)", v));
    assert!(media_matches("(800px >= width >= 400px)", v));
    assert!(media_matches("(1000px > width > 500px)", v));
    assert!(media_matches("(400px < height <= 600px)", v));
    assert!(!media_matches("(600px < height <= 900px)", v));
}

#[test]
fn range_invalid_combinations_rejected() {
    let v = vp(800.0, 600.0, 1.0);
    assert!(!media_matches("(400px <= width >= 800px)", v));
    assert!(!media_matches("(400px = width <= 800px)", v));
    assert!(!media_matches("(min-width >= 400px)", v));
    assert!(!media_matches("(max-height <= 800px)", v));
}

// =========================================================================
// 4. Orientation, resolution, aspect-ratio
// =========================================================================

#[test]
fn orientation_landscape() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("(orientation: landscape)", v));
    assert!(!media_matches("(orientation: portrait)", v));
}

#[test]
fn orientation_portrait_and_square() {
    assert!(media_matches("(orientation: portrait)", vp(390.0, 844.0, 2.0)));
    assert!(!media_matches("(orientation: landscape)", vp(390.0, 844.0, 2.0)));
    // Square is portrait per MQ4 (`height >= width`)
    assert!(media_matches("(orientation: portrait)", vp(500.0, 500.0, 1.0)));
    assert!(!media_matches("(orientation: landscape)", vp(500.0, 500.0, 1.0)));
    assert!(media_matches("(orientation)", vp(500.0, 500.0, 1.0)));
    assert!(!media_matches("(orientation: square)", vp(500.0, 500.0, 1.0)));
}

#[test]
fn resolution_dppx_x_dpi_dpcm() {
    let retina = vp(1280.0, 720.0, 2.0);
    let std1x = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("(resolution: 2dppx)", retina));
    assert!(media_matches("(resolution: 2x)", retina));
    assert!(media_matches("(resolution: 192dpi)", retina));
    assert!(media_matches("(min-resolution: 37dpcm)", std1x));
    assert!(!media_matches("(max-resolution: 96dpi)", retina));
    assert!(media_matches("(max-resolution: 96dpi)", std1x));
}

#[test]
fn resolution_range_and_invalid_values() {
    let retina = vp(1280.0, 720.0, 2.0);
    assert!(media_matches("(1dppx <= resolution <= 2dppx)", retina));
    assert!(media_matches("(resolution >= 192dpi)", retina));
    assert!(media_matches("(resolution)", retina));
    assert!(!media_matches("(resolution: -1dppx)", retina));
    assert!(!media_matches("(resolution: 2)", retina));
}

#[test]
fn aspect_ratio_plain_and_range() {
    let v = vp(1600.0, 900.0, 1.0);
    assert!(media_matches("(aspect-ratio: 16/9)", v));
    assert!(media_matches("(min-aspect-ratio: 4/3)", v));
    assert!(!media_matches("(max-aspect-ratio: 4/3)", v));
    assert!(media_matches("(1/1 <= aspect-ratio <= 2/1)", v));
}

// =========================================================================
// 5. User preferences & interaction capabilities
// =========================================================================

#[test]
fn prefers_color_scheme_light() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("(prefers-color-scheme: light)", v));
    assert!(!media_matches("(prefers-color-scheme: dark)", v));
    assert!(media_matches("(prefers-color-scheme)", v));
    assert!(!media_matches("(prefers-color-scheme: sepia)", v));
}

#[test]
fn prefers_reduced_motion_no_preference() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("(prefers-reduced-motion: no-preference)", v));
    assert!(!media_matches("(prefers-reduced-motion: reduce)", v));
    assert!(!media_matches("(prefers-reduced-motion)", v));
}

#[test]
fn hover_and_any_hover() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("(hover: hover)", v));
    assert!(!media_matches("(hover: none)", v));
    assert!(media_matches("(hover)", v));
    assert!(media_matches("(any-hover: hover)", v));
}

#[test]
fn pointer_and_any_pointer() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("(pointer: fine)", v));
    assert!(!media_matches("(pointer: coarse)", v));
    assert!(!media_matches("(pointer: none)", v));
    assert!(media_matches("(pointer)", v));
    assert!(media_matches("(any-pointer: fine)", v));
}

// =========================================================================
// 6. Boolean combinators, Kleene 3-valued logic, hostile inputs
// =========================================================================

#[test]
fn logical_and_chains() {
    let v = vp(1280.0, 720.0, 2.0);
    assert!(media_matches("screen and (min-width: 1000px) and (max-width: 1400px)", v));
    assert!(media_matches("only screen and (hover: hover) and (pointer: fine)", v));
    assert!(!media_matches("screen and (min-width: 1000px) and (max-width: 1200px)", v));
}

#[test]
fn logical_or_and_nested_not() {
    let v = vp(1280.0, 720.0, 2.0);
    assert!(media_matches("((max-width: 500px) or (min-width: 1000px))", v));
    assert!(media_matches("screen and ((max-width: 500px) or (resolution >= 2dppx))", v));
    assert!(media_matches("not (max-width: 500px)", v));
    assert!(media_matches("screen and not (max-width: 500px)", v));
    assert!(media_matches("(not (max-width: 500px)) and (orientation: landscape)", v));
}

#[test]
fn kleene_three_valued_unknown_logic() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(!media_matches("(unknown-feat: 1)", v));
    assert!(!media_matches("not (unknown-feat: 1)", v));
    assert!(!media_matches("not screen and (unknown-feat: 1)", v));
    assert!(media_matches("not print and (unknown-feat: 1)", v));
    assert!(media_matches("(unknown-feat: 1) or (min-width: 100px)", v));
}

#[test]
fn mixing_and_or_without_parens_rejected() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(!media_matches("(min-width: 100px) and (max-width: 2000px) or (max-width: 50px)", v));
    assert!(!media_matches("screen and (min-width: 100px) or (max-width: 50px)", v));
    assert!(!media_matches("not (min-width: 500px) and (max-width: 2000px)", v));
}

#[test]
fn hostile_media_inputs_never_panic() {
    let v = vp(1280.0, 720.0, 1.0);
    let deep = format!("{}(width > 0px){}", "(".repeat(200), ")".repeat(200));
    assert!(!media_matches(&deep, v));
    assert!(!media_matches("((((((", v));
    assert!(!media_matches("))))))", v));
    assert!(!media_matches("screen and /* unclosed", v));
    assert!(!media_matches("(min-width: 1e9999px)", v));
}

#[test]
fn media_uppercase_keywords_and_units() {
    let v = vp(1280.0, 720.0, 2.0);
    assert!(media_matches("SCREEN AND (MIN-WIDTH: 600PX) AND (ORIENTATION: LANDSCAPE)", v));
    assert!(media_matches("(RESOLUTION: 2DPPX) AND (PREFERS-COLOR-SCHEME: LIGHT)", v));
    assert!(media_matches("(HOVER: HOVER) AND (POINTER: FINE)", v));
}

#[test]
fn media_comments_between_tokens() {
    let v = vp(800.0, 600.0, 1.0);
    assert!(media_matches("screen /*a*/ and /*b*/ (/*c*/ min-width /*d*/ : /*e*/ 500px /*f*/)", v));
}

#[test]
fn media_device_width_and_height_aliases() {
    let v = vp(1024.0, 768.0, 1.0);
    assert!(media_matches("(device-width: 1024px) and (device-height: 768px)", v));
    assert!(media_matches("(min-device-width: 800px) and (max-device-height: 800px)", v));
}

#[test]
fn media_negative_length_comparisons() {
    let v = vp(800.0, 600.0, 1.0);
    assert!(media_matches("(min-width: -10px)", v));
    assert!(!media_matches("(max-width: -10px)", v));
    assert!(!media_matches("(width: -10px)", v));
    assert!(media_matches("(width >= -10px)", v));
}

#[test]
fn media_height_range_single_and_reversed() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("(height >= 720px)", v));
    assert!(!media_matches("(height > 720px)", v));
    assert!(media_matches("(700px < height)", v));
    assert!(media_matches("(800px >= height)", v));
}

#[test]
fn media_color_and_monochrome_features() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("(color)", v));
    assert!(media_matches("(min-color: 8)", v));
    assert!(!media_matches("(min-color: 16)", v));
    assert!(!media_matches("(monochrome)", v));
    assert!(media_matches("(monochrome: 0)", v));
}

#[test]
fn media_aspect_ratio_decimal_and_zero_height() {
    assert!(media_matches("(aspect-ratio: 1.5)", vp(900.0, 600.0, 1.0)));
    assert!(!media_matches("(aspect-ratio: 16/9)", vp(900.0, 0.0, 1.0)));
    assert!(!media_matches("(aspect-ratio)", vp(900.0, 0.0, 1.0)));
}

#[test]
fn media_scientific_notation_leading_dot_and_q_unit() {
    assert!(media_matches("(width: 1e2px)", vp(100.0, 100.0, 1.0)));
    assert!(media_matches("(width: .5in)", vp(48.0, 100.0, 1.0)));
    // 101.6q = 1in = 96px
    assert!(media_matches("(width: 101.6q)", vp(96.0, 100.0, 1.0)));
}

#[test]
fn media_empty_parens_is_unknown() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(!media_matches("()", v));
    assert!(!media_matches("not ()", v));
    assert!(media_matches("() or (min-width: 100px)", v));
}

#[test]
fn media_deeply_parenthesized_valid_condition() {
    let v = vp(1280.0, 720.0, 1.0);
    assert!(media_matches("(((min-width: 100px)) and ((max-width: 2000px)))", v));
    assert!(media_matches("not (width < 500px)", v));
}

#[test]
fn media_zero_scale_and_nan_viewport_safe() {
    assert!(!media_matches("(resolution)", vp(1280.0, 720.0, 0.0)));
    let nan = vp(f32::NAN, f32::NAN, f32::NAN);
    assert!(!media_matches("(min-width: 100px)", nan));
    assert!(!media_matches("(max-width: 100px)", nan));
    assert!(!media_matches("(resolution >= 1dppx)", nan));
}
