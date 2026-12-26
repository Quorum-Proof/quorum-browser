//! Computed style: `anvil-css` writes it, `anvil-layout` and `anvil-paint` read it.
use crate::{Color, NodeId};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Length { #[default] Auto, Px(f32), Percent(f32), /** px + percent, from calc() */ Calc(f32, f32), MinContent, MaxContent, FitContent }
impl Length {
    pub fn resolve(&self, basis: f32) -> Option<f32> {
        match *self { Length::Px(p) => Some(p), Length::Percent(p) => Some(basis * p / 100.0), Length::Calc(p, c) => Some(p + basis * c / 100.0), _ => None }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sides<T> { pub top: T, pub right: T, pub bottom: T, pub left: T }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Display { None, Contents, Block, #[default] Inline, InlineBlock, FlowRoot, Flex, InlineFlex, Grid, InlineGrid, ListItem, Table, InlineTable, TableRowGroup, TableHeaderGroup, TableFooterGroup, TableRow, TableCell, TableCaption, TableColumn, TableColumnGroup }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Position { #[default] Static, Relative, Absolute, Fixed, Sticky }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Float { #[default] None, Left, Right }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Clear { #[default] None, Left, Right, Both }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoxSizing { #[default] ContentBox, BorderBox }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Overflow { #[default] Visible, Hidden, Clip, Scroll, Auto }
impl Overflow {
    /// A scroll container. `clip` only cuts off: it doesn't scroll, hold sticky boxes or start a new block context.
    pub fn scrolls(self) -> bool { matches!(self, Overflow::Hidden | Overflow::Scroll | Overflow::Auto) }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Visibility { #[default] Visible, Hidden, Collapse }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign { #[default] Start, End, Left, Right, Center, Justify }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WhiteSpace { #[default] Normal, NoWrap, Pre, PreWrap, PreLine, BreakSpaces }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextTransform { #[default] None, Uppercase, Lowercase, Capitalize }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BorderStyle { #[default] None, Hidden, Solid, Dashed, Dotted, Double, Groove, Ridge, Inset, Outset }
/// Extra information for flex-basis. For functions flex_basis holds the argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlexBasisKind { #[default] Normal, Content, Fit, Stretch, MixedZeroPercent }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlexDirection { #[default] Row, RowReverse, Column, ColumnReverse }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlexWrap { #[default] NoWrap, Wrap, WrapReverse }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align { #[default] Normal, Auto, Start, End, FlexStart, FlexEnd, Center, Baseline, Stretch, SpaceBetween, SpaceAround, SpaceEvenly }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ObjectFit { #[default] Fill, Contain, Cover, None, ScaleDown }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackgroundBox { #[default] BorderBox, PaddingBox, ContentBox, Text }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackgroundAttachment { #[default] Scroll, Fixed, Local }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextDecorationStyle { #[default] Solid, Double, Dotted, Dashed, Wavy }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendMode {
    #[default] Normal, Multiply, Screen, Overlay, Darken, Lighten, ColorDodge, ColorBurn,
    HardLight, SoftLight, Difference, Exclusion, Hue, Saturation, Color, Luminosity,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outline { pub width: f32, pub style: BorderStyle, pub color: Color, pub offset: f32, pub auto: bool }
impl Default for Outline {
    fn default() -> Self { Self { width: 0.0, style: BorderStyle::None, color: Color::BLACK, offset: 0.0, auto: false } }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GeometryBox { #[default] BorderBox, PaddingBox, ContentBox, MarginBox, FillBox, StrokeBox, ViewBox }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClipFillRule { #[default] NonZero, EvenOdd }
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShapeRadius { Length(Length), ClosestSide, FarthestSide }
#[derive(Debug, Clone, PartialEq)]
pub enum ClipPath {
    Inset { top: Length, right: Length, bottom: Length, left: Length, radius: [Length; 4], box_: GeometryBox },
    Circle { radius: ShapeRadius, center: (Length, Length), box_: GeometryBox },
    Ellipse { rx: ShapeRadius, ry: ShapeRadius, center: (Length, Length), box_: GeometryBox },
    Polygon { fill_rule: ClipFillRule, points: Vec<(Length, Length)>, box_: GeometryBox },
    BoxOnly(GeometryBox),
}
#[derive(Debug, Clone, PartialEq)]
pub enum FilterOp {
    Blur(f32),
    Brightness(f32),
    Contrast(f32),
    Grayscale(f32),
    Sepia(f32),
    Saturate(f32),
    HueRotate(f32),
    Invert(f32),
    Opacity(f32),
    DropShadow { dx: f32, dy: f32, blur: f32, color: Color },
}
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Border { pub width: f32, pub style: BorderStyle, pub color: Color }
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum VerticalAlign { #[default] Baseline, Sub, Super, Top, TextTop, Middle, Bottom, TextBottom, Px(f32) }
#[derive(Debug, Clone, PartialEq)]
pub struct FontSpec { pub families: Vec<String>, pub size: f32, pub weight: u16, pub italic: bool, pub letter_spacing: f32, pub word_spacing: f32 }
impl Default for FontSpec { fn default() -> Self { Self { families: vec!["serif".into()], size: 16.0, weight: 400, italic: false, letter_spacing: 0.0, word_spacing: 0.0 } } }
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorStop { pub color: Color, pub pos: Option<Length> }
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LinearDirection { Angle(f32), Corner { to_right: bool, to_bottom: bool } }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RadialExtent { ClosestSide, FarthestSide, ClosestCorner, #[default] FarthestCorner }
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RadialSize { Extent(RadialExtent), CircleRadius(Length), EllipseRadii(Length, Length) }
#[derive(Debug, Clone, PartialEq)]
pub enum BackgroundImage {
    Url(String),
    Linear { dir: LinearDirection, stops: Vec<ColorStop>, repeating: bool },
    Radial { stops: Vec<ColorStop>, circle: bool, size: RadialSize, center: (Length, Length), repeating: bool },
    Conic { from_angle: f32, center: (Length, Length), stops: Vec<ColorStop>, repeating: bool },
}
#[derive(Debug, Clone, PartialEq)]
pub struct BackgroundLayer {
    pub image: BackgroundImage,
    pub size: BgSize,
    pub pos: (Length, Length),
    pub repeat: (bool, bool),
    pub clip: BackgroundBox,
    pub origin: BackgroundBox,
    pub attachment: BackgroundAttachment,
}
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum BgSize { #[default] Auto, Cover, Contain, Fixed(Length, Length) }
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow { pub dx: f32, pub dy: f32, pub blur: f32, pub spread: f32, pub color: Color, pub inset: bool }
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Track {
    Px(f32), Percent(f32), Calc(f32, f32), Fr(f32), Auto, MinContent, MaxContent,
    MinMaxFr(f32, f32), MinMaxPx(f32, f32), FitContent(f32),
    // Resolve percentage and mixed bounds against the final grid axis.
    MinMax(Length, Length), MinMaxFlex(Length, f32), FitContentLimit(Length),
}
#[derive(Debug, Clone, PartialEq)]
pub enum GridTrack {
    One(Track), Repeat(u16, Vec<Track>), AutoFill(Vec<Track>), AutoFit(Vec<Track>),
    Pattern(Box<GridRepeat>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridRepeatCount { Exact(u16), AutoFill, AutoFit }

/// Retain named patterns as written until layout knows how many copies fit.
/// Offsets in lines are relative to the start of each copy. Offsets in
/// following are relative to the end of the whole repeated group.
#[derive(Debug, Clone, PartialEq)]
pub struct GridRepeat {
    pub count: GridRepeatCount,
    pub tracks: Vec<Track>,
    pub lines: Vec<(u16, String)>,
    pub following: Vec<(u16, String)>,
}

impl GridTrack {
    pub fn pattern(&self) -> (GridRepeatCount, &[Track]) {
        use GridRepeatCount::*;
        match self {
            Self::One(t) => (Exact(1), std::slice::from_ref(t)),
            Self::Repeat(n, tracks) => (Exact(*n), tracks),
            Self::AutoFit(tracks) => (AutoFit, tracks),
            Self::AutoFill(tracks) => (AutoFill, tracks),
            Self::Pattern(rep) => (rep.count, &rep.tracks),
        }
    }

    /// Report one-based line numbers using the actual expanded template length.
    /// An implicit track or a gap never consumes a repetition.
    pub fn visit_repeat_lines(tracks: &[GridTrack], expanded: usize, mut visit: impl FnMut(u16, &str)) {
        if !tracks.iter().any(|t| matches!(t, Self::Pattern(_))) { return; }
        let fixed = tracks.iter().map(|track| match track.pattern() {
            (GridRepeatCount::Exact(n), pattern) => n as usize * pattern.len(),
            _ => 0,
        }).sum();
        let mut before = 0usize;
        // Bound both the bytes retained and the work spent expanding names.
        let mut budget = 4 * 1024 * 1024usize;
        let mut emit = |offset: usize, name: &str| {
            let Some(left) = budget.checked_sub(name.len() + 16) else { return false };
            budget = left;
            if offset > expanded || offset >= u16::MAX as usize { return false; }
            visit((offset + 1) as u16, name);
            true
        };
        for track in tracks {
            let (count, pattern) = track.pattern();
            let width = pattern.len();
            if width == 0 { continue; }
            let copies = match count {
                GridRepeatCount::Exact(n) => n as usize,
                _ => expanded.saturating_sub(fixed) / width,
            }.min(expanded.saturating_sub(before) / width);
            if let Self::Pattern(rep) = track {
                if !rep.lines.is_empty() {
                    for i in 0..copies {
                        for (line, name) in &rep.lines {
                            if !emit(before + i * width + *line as usize, name) { return; }
                        }
                    }
                }
                for (line, name) in &rep.following {
                    if !emit(before + copies * width + *line as usize, name) { return; }
                }
            }
            before += copies * width;
        }
    }
}
#[derive(Debug, Clone, PartialEq, Default)]
pub enum GridLine {
    #[default] Auto,
    Line(i16),
    Span(u16),
    Named(String),
    NamedLine(i16, String),
    NamedSpan(u16, String),
}
/// 2D affine matrix [a b c d e f]; percentages in translate are already split out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform { pub m: [f32; 6], pub translate_percent: (f32, f32) }

#[derive(Debug, Clone, PartialEq)]
pub struct ComputedStyle {
    pub display: Display, pub position: Position, pub float: Float, pub clear: Clear, pub box_sizing: BoxSizing,
    pub overflow_x: Overflow, pub overflow_y: Overflow, pub visibility: Visibility, pub opacity: f32, pub z_index: Option<i32>,
    pub width: Length, pub height: Length, pub min_width: Length, pub min_height: Length, pub max_width: Option<Length>, pub max_height: Option<Length>,
    pub aspect_ratio: Option<f32>, pub inset: Sides<Length>, pub margin: Sides<Length>, pub padding: Sides<Length>, pub border: Sides<Border>,
    /// top-left, top-right, bottom-right, bottom-left
    pub radius: [Length; 4],
    pub color: Color, pub background_color: Color, pub background: Vec<BackgroundLayer>,
    pub background_clip: BackgroundBox, pub background_origin: BackgroundBox, pub background_attachment: BackgroundAttachment,
    pub shadows: Vec<Shadow>, pub text_shadows: Vec<Shadow>,
    pub outline: Outline, pub clip_path: Option<ClipPath>, pub filter: Vec<FilterOp>, pub mix_blend_mode: BlendMode,
    /// `isolation: isolate`; and a `will-change` or `contain` value that stacks on its own
    pub isolate: bool, pub will_change_stacks: bool, pub contain_stacks: bool,
    pub font: FontSpec, /** used line height in px, None = normal */ pub line_height: Option<f32>,
    pub text_align: TextAlign, pub text_indent: Length, pub text_transform: TextTransform, pub white_space: WhiteSpace, pub vertical_align: VerticalAlign,
    pub underline: bool, pub line_through: bool, pub overline: bool,
    pub text_decoration_color: Option<Color>, pub text_decoration_style: TextDecorationStyle,
    pub text_underline_offset: Option<Length>, pub text_decoration_thickness: Option<Length>,
    pub text_fill_color: Option<Color>, pub color_scheme_dark: bool,
    pub text_overflow_ellipsis: bool, pub overflow_wrap_anywhere: bool, pub word_break_all: bool, pub rtl: bool,
    pub list_style: String, pub flex_direction: FlexDirection, pub flex_wrap: FlexWrap, pub flex_grow: f32, pub flex_shrink: f32, pub flex_basis: Length, pub flex_basis_kind: FlexBasisKind, pub order: i32,
    pub justify_content: Align, pub align_items: Align, pub align_self: Align, pub align_content: Align, pub justify_items: Align, pub justify_self: Align,
    pub row_gap: Length, pub column_gap: Length, pub grid_columns: Vec<GridTrack>, pub grid_rows: Vec<GridTrack>, pub grid_auto_columns: Vec<Track>, pub grid_auto_rows: Vec<Track>,
    pub grid_areas: Vec<Vec<String>>, pub grid_auto_flow_column: bool, pub grid_auto_flow_dense: bool, pub grid_row: (GridLine, GridLine), pub grid_column: (GridLine, GridLine),
    pub object_fit: ObjectFit, pub object_position: (Length, Length), pub transform: Option<Transform>, pub transform_origin: (Length, Length), pub border_collapse: bool, pub border_spacing: (f32, f32), pub table_fixed: bool, pub caption_bottom: bool,
    /** `[name]` of explicit grid lines; the first line is 1 */ pub grid_column_lines: Vec<(u16, String)>, pub grid_row_lines: Vec<(u16, String)>,
    pub pointer_events_none: bool, pub cursor: String, pub content: Option<String>, pub custom: Arc<BTreeMap<String, String>>,
}
impl ComputedStyle {
    /// Starts a stacking context whatever its position and z-index. Paint and hit testing must agree on this.
    pub fn stacks_alone(&self) -> bool {
        self.opacity < 1.0 || self.transform.is_some() || self.clip_path.is_some() || !self.filter.is_empty() || self.mix_blend_mode != BlendMode::Normal
            || self.isolate || self.will_change_stacks || self.contain_stacks
    }
}
impl Default for ComputedStyle {
    fn default() -> Self {
        Self {
            display: Display::Inline, position: Position::Static, float: Float::None, clear: Clear::None, box_sizing: BoxSizing::ContentBox,
            overflow_x: Overflow::Visible, overflow_y: Overflow::Visible, visibility: Visibility::Visible, opacity: 1.0, z_index: None,
            width: Length::Auto, height: Length::Auto, min_width: Length::Auto, min_height: Length::Auto, max_width: None, max_height: None,
            aspect_ratio: None, inset: Sides::default(), margin: zero(), padding: zero(), border: Sides::default(), radius: [Length::Px(0.0); 4],
            color: Color::BLACK, background_color: Color::TRANSPARENT, background: vec![],
            background_clip: BackgroundBox::BorderBox, background_origin: BackgroundBox::PaddingBox, background_attachment: BackgroundAttachment::Scroll,
            shadows: vec![], text_shadows: vec![],
            outline: Outline::default(), clip_path: None, filter: vec![], mix_blend_mode: BlendMode::Normal, isolate: false, will_change_stacks: false, contain_stacks: false,
            font: FontSpec::default(), line_height: None, text_align: TextAlign::Start, text_indent: Length::Px(0.0), text_transform: TextTransform::None,
            white_space: WhiteSpace::Normal, vertical_align: VerticalAlign::Baseline, underline: false, line_through: false, overline: false,
            text_decoration_color: None, text_decoration_style: TextDecorationStyle::Solid,
            text_underline_offset: None, text_decoration_thickness: None,
            text_fill_color: None, color_scheme_dark: false,
            text_overflow_ellipsis: false,
            overflow_wrap_anywhere: false, word_break_all: false, rtl: false, list_style: "disc".into(),
            flex_direction: FlexDirection::Row, flex_wrap: FlexWrap::NoWrap, flex_grow: 0.0, flex_shrink: 1.0, flex_basis: Length::Auto, flex_basis_kind: FlexBasisKind::Normal, order: 0,
            justify_content: Align::Normal, align_items: Align::Normal, align_self: Align::Auto, align_content: Align::Normal, justify_items: Align::Normal, justify_self: Align::Auto,
            row_gap: Length::Px(0.0), column_gap: Length::Px(0.0), grid_columns: vec![], grid_rows: vec![], grid_auto_columns: vec![], grid_auto_rows: vec![],
            grid_areas: vec![], grid_auto_flow_column: false, grid_auto_flow_dense: false, grid_row: Default::default(), grid_column: Default::default(),
            object_fit: ObjectFit::Fill, object_position: (Length::Percent(50.0), Length::Percent(50.0)), transform: None, transform_origin: (Length::Percent(50.0), Length::Percent(50.0)), border_collapse: false, border_spacing: (0.0, 0.0), table_fixed: false, caption_bottom: false, grid_column_lines: vec![], grid_row_lines: vec![],
            pointer_events_none: false, cursor: "auto".into(), content: None, custom: Arc::default(),
        }
    }
}
fn zero() -> Sides<Length> { Sides { top: Length::Px(0.0), right: Length::Px(0.0), bottom: Length::Px(0.0), left: Length::Px(0.0) } }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pseudo { Before, After, Marker, Placeholder }
#[derive(Debug, Clone, Default)]
pub struct StyleMap { pub nodes: HashMap<NodeId, Arc<ComputedStyle>>, pub pseudo: HashMap<(NodeId, Pseudo), Arc<ComputedStyle>> }
impl StyleMap { pub fn get(&self, n: NodeId) -> Option<&ComputedStyle> { self.nodes.get(&n).map(|a| &**a) } }
