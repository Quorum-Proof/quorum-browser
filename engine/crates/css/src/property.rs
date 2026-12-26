//! Typed CSS property identifiers, CSS-wide keywords, and specified values.

use crate::calc::LengthExpr;
use crate::color::CssColor;
use anvil_types::{
    Align, BackgroundAttachment, BackgroundBox, BlendMode, BorderStyle, BoxSizing, Clear,
    ClipFillRule, Display, FlexDirection, FlexWrap, Float, GeometryBox, GridLine, LinearDirection,
    ObjectFit, Overflow, Position, RadialExtent, TextAlign, TextDecorationStyle, TextTransform,
    Visibility, WhiteSpace,
};

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum PropertyId {
    Display = 0,
    Position,
    Float,
    Clear,
    BoxSizing,
    OverflowX,
    OverflowY,
    Visibility,
    Opacity,
    ZIndex,
    Width,
    Height,
    MinWidth,
    MinHeight,
    MaxWidth,
    MaxHeight,
    AspectRatio,
    Top,
    Right,
    Bottom,
    Left,
    InsetInlineStart,
    InsetInlineEnd,
    MarginTop,
    MarginRight,
    MarginBottom,
    MarginLeft,
    MarginInlineStart,
    MarginInlineEnd,
    PaddingTop,
    PaddingRight,
    PaddingBottom,
    PaddingLeft,
    PaddingInlineStart,
    PaddingInlineEnd,
    BorderTopWidth,
    BorderRightWidth,
    BorderBottomWidth,
    BorderLeftWidth,
    BorderInlineStartWidth,
    BorderInlineEndWidth,
    BorderTopStyle,
    BorderRightStyle,
    BorderBottomStyle,
    BorderLeftStyle,
    BorderInlineStartStyle,
    BorderInlineEndStyle,
    BorderTopColor,
    BorderRightColor,
    BorderBottomColor,
    BorderLeftColor,
    BorderInlineStartColor,
    BorderInlineEndColor,
    BorderTopLeftRadius,
    BorderTopRightRadius,
    BorderBottomRightRadius,
    BorderBottomLeftRadius,
    Color,
    BackgroundColor,
    BackgroundImage,
    BackgroundSize,
    BackgroundPositionX,
    BackgroundPositionY,
    BackgroundRepeat,
    BackgroundClip,
    BackgroundOrigin,
    BackgroundAttachment,
    BoxShadow,
    TextShadow,
    ClipPath,
    Filter,
    MixBlendMode,
    Isolation,
    WillChange,
    Contain,
    OutlineWidth,
    OutlineStyle,
    OutlineColor,
    OutlineOffset,
    FontFamily,
    FontSize,
    FontWeight,
    FontStyle,
    LetterSpacing,
    WordSpacing,
    LineHeight,
    TextAlign,
    TextIndent,
    TextTransform,
    WhiteSpace,
    VerticalAlign,
    TextDecorationLine,
    TextDecorationColor,
    TextDecorationStyle,
    TextUnderlineOffset,
    TextDecorationThickness,
    WebkitTextFillColor,
    ColorScheme,
    TextOverflow,
    OverflowWrap,
    WordBreak,
    Direction,
    ListStyleType,
    FlexDirection,
    FlexWrap,
    FlexGrow,
    FlexShrink,
    FlexBasis,
    Order,
    JustifyContent,
    AlignItems,
    AlignSelf,
    AlignContent,
    JustifyItems,
    JustifySelf,
    RowGap,
    ColumnGap,
    GridTemplateColumns,
    GridTemplateRows,
    GridAutoColumns,
    GridAutoRows,
    GridTemplateAreas,
    GridAutoFlow,
    GridRowStart,
    GridRowEnd,
    GridColumnStart,
    GridColumnEnd,
    ObjectFit,
    ObjectPosition,
    Transform,
    TransformOrigin,
    BorderCollapse,
    TableLayout,
    CaptionSide,
    BorderSpacing,
    PointerEvents,
    Cursor,
    Content,
    ContainerType,
    ContainerName,
}

pub(crate) const NUM_PROPS: usize = PropertyId::ContainerName as usize + 1;

impl PropertyId {
    #[inline]
    pub(crate) fn idx(self) -> usize {
        self as usize
    }

    pub(crate) fn is_inherited(self) -> bool {
        matches!(
            self,
            Self::Visibility
                | Self::Color
                | Self::FontFamily
                | Self::FontSize
                | Self::FontWeight
                | Self::FontStyle
                | Self::LetterSpacing
                | Self::WordSpacing
                | Self::LineHeight
                | Self::TextAlign
                | Self::TextIndent
                | Self::TextTransform
                | Self::WhiteSpace
                | Self::OverflowWrap
                | Self::WordBreak
                | Self::Direction
                | Self::ListStyleType
                | Self::TextShadow
                | Self::TextUnderlineOffset
                | Self::WebkitTextFillColor
                | Self::ColorScheme
                | Self::BorderCollapse
                | Self::CaptionSide
                | Self::BorderSpacing
                | Self::PointerEvents
                | Self::Cursor
        )
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        // Case-insensitive match on standard CSS property names
        let lower = name.to_ascii_lowercase();
        Some(match lower.as_str() {
            "display" => Self::Display,
            "position" => Self::Position,
            "float" => Self::Float,
            "clear" => Self::Clear,
            "box-sizing" => Self::BoxSizing,
            "overflow-x" | "overflow-inline" => Self::OverflowX,
            "overflow-y" | "overflow-block" => Self::OverflowY,
            "visibility" => Self::Visibility,
            "opacity" => Self::Opacity,
            "z-index" => Self::ZIndex,
            "width" | "inline-size" => Self::Width,
            "height" | "block-size" => Self::Height,
            "min-width" | "min-inline-size" => Self::MinWidth,
            "min-height" | "min-block-size" => Self::MinHeight,
            "max-width" | "max-inline-size" => Self::MaxWidth,
            "max-height" | "max-block-size" => Self::MaxHeight,
            "aspect-ratio" => Self::AspectRatio,
            "top" | "inset-block-start" => Self::Top,
            "right" => Self::Right,
            "bottom" | "inset-block-end" => Self::Bottom,
            "left" => Self::Left,
            "inset-inline-start" => Self::InsetInlineStart,
            "inset-inline-end" => Self::InsetInlineEnd,
            "margin-top" | "margin-block-start" => Self::MarginTop,
            "margin-right" => Self::MarginRight,
            "margin-bottom" | "margin-block-end" => Self::MarginBottom,
            "margin-left" => Self::MarginLeft,
            "margin-inline-start" => Self::MarginInlineStart,
            "margin-inline-end" => Self::MarginInlineEnd,
            "padding-top" | "padding-block-start" => Self::PaddingTop,
            "padding-right" => Self::PaddingRight,
            "padding-bottom" | "padding-block-end" => Self::PaddingBottom,
            "padding-left" => Self::PaddingLeft,
            "padding-inline-start" => Self::PaddingInlineStart,
            "padding-inline-end" => Self::PaddingInlineEnd,
            "border-top-width" | "border-block-start-width" => Self::BorderTopWidth,
            "border-right-width" => Self::BorderRightWidth,
            "border-bottom-width" | "border-block-end-width" => Self::BorderBottomWidth,
            "border-left-width" => Self::BorderLeftWidth,
            "border-inline-start-width" => Self::BorderInlineStartWidth,
            "border-inline-end-width" => Self::BorderInlineEndWidth,
            "border-top-style" | "border-block-start-style" => Self::BorderTopStyle,
            "border-right-style" => Self::BorderRightStyle,
            "border-bottom-style" | "border-block-end-style" => Self::BorderBottomStyle,
            "border-left-style" => Self::BorderLeftStyle,
            "border-inline-start-style" => Self::BorderInlineStartStyle,
            "border-inline-end-style" => Self::BorderInlineEndStyle,
            "border-top-color" | "border-block-start-color" => Self::BorderTopColor,
            "border-right-color" => Self::BorderRightColor,
            "border-bottom-color" | "border-block-end-color" => Self::BorderBottomColor,
            "border-left-color" => Self::BorderLeftColor,
            "border-inline-start-color" => Self::BorderInlineStartColor,
            "border-inline-end-color" => Self::BorderInlineEndColor,
            "border-top-left-radius" | "border-start-start-radius" => Self::BorderTopLeftRadius,
            "border-top-right-radius" | "border-start-end-radius" => Self::BorderTopRightRadius,
            "border-bottom-right-radius" | "border-end-end-radius" => Self::BorderBottomRightRadius,
            "border-bottom-left-radius" | "border-end-start-radius" => Self::BorderBottomLeftRadius,
            "color" => Self::Color,
            "background-color" => Self::BackgroundColor,
            "background-image" => Self::BackgroundImage,
            "background-size" => Self::BackgroundSize,
            "background-position-x" => Self::BackgroundPositionX,
            "background-position-y" => Self::BackgroundPositionY,
            "background-repeat" => Self::BackgroundRepeat,
            "background-clip" | "-webkit-background-clip" => Self::BackgroundClip,
            "background-origin" => Self::BackgroundOrigin,
            "background-attachment" => Self::BackgroundAttachment,
            "box-shadow" => Self::BoxShadow,
            "text-shadow" => Self::TextShadow,
            "clip-path" | "-webkit-clip-path" => Self::ClipPath,
            "filter" | "-webkit-filter" => Self::Filter,
            "mix-blend-mode" => Self::MixBlendMode,
            "isolation" => Self::Isolation,
            "will-change" => Self::WillChange,
            "contain" => Self::Contain,
            "outline-width" => Self::OutlineWidth,
            "outline-style" => Self::OutlineStyle,
            "outline-color" => Self::OutlineColor,
            "outline-offset" => Self::OutlineOffset,
            "font-family" => Self::FontFamily,
            "font-size" => Self::FontSize,
            "font-weight" => Self::FontWeight,
            "font-style" => Self::FontStyle,
            "letter-spacing" => Self::LetterSpacing,
            "word-spacing" => Self::WordSpacing,
            "line-height" => Self::LineHeight,
            "text-align" => Self::TextAlign,
            "text-indent" => Self::TextIndent,
            "text-transform" => Self::TextTransform,
            "white-space" => Self::WhiteSpace,
            "vertical-align" => Self::VerticalAlign,
            "text-decoration-line" => Self::TextDecorationLine,
            "text-decoration-color" => Self::TextDecorationColor,
            "text-decoration-style" => Self::TextDecorationStyle,
            "text-underline-offset" => Self::TextUnderlineOffset,
            "text-decoration-thickness" => Self::TextDecorationThickness,
            "-webkit-text-fill-color" => Self::WebkitTextFillColor,
            "color-scheme" => Self::ColorScheme,
            "text-overflow" => Self::TextOverflow,
            "overflow-wrap" | "word-wrap" => Self::OverflowWrap,
            "word-break" => Self::WordBreak,
            "direction" => Self::Direction,
            "list-style-type" => Self::ListStyleType,
            "flex-direction" => Self::FlexDirection,
            "flex-wrap" => Self::FlexWrap,
            "flex-grow" => Self::FlexGrow,
            "flex-shrink" => Self::FlexShrink,
            "flex-basis" => Self::FlexBasis,
            "order" => Self::Order,
            "justify-content" => Self::JustifyContent,
            "align-items" => Self::AlignItems,
            "align-self" => Self::AlignSelf,
            "align-content" => Self::AlignContent,
            "justify-items" => Self::JustifyItems,
            "justify-self" => Self::JustifySelf,
            "row-gap" | "grid-row-gap" => Self::RowGap,
            "column-gap" | "grid-column-gap" => Self::ColumnGap,
            "grid-template-columns" => Self::GridTemplateColumns,
            "grid-template-rows" => Self::GridTemplateRows,
            "grid-auto-columns" => Self::GridAutoColumns,
            "grid-auto-rows" => Self::GridAutoRows,
            "grid-template-areas" => Self::GridTemplateAreas,
            "grid-auto-flow" => Self::GridAutoFlow,
            "grid-row-start" => Self::GridRowStart,
            "grid-row-end" => Self::GridRowEnd,
            "grid-column-start" => Self::GridColumnStart,
            "grid-column-end" => Self::GridColumnEnd,
            "object-fit" => Self::ObjectFit,
            "object-position" => Self::ObjectPosition,
            "transform" => Self::Transform,
            "transform-origin" => Self::TransformOrigin,
            "border-collapse" => Self::BorderCollapse,
            "table-layout" => Self::TableLayout,
            "caption-side" => Self::CaptionSide,
            "border-spacing" => Self::BorderSpacing,
            "pointer-events" => Self::PointerEvents,
            "cursor" => Self::Cursor,
            "content" => Self::Content,
            "container-type" => Self::ContainerType,
            "container-name" => Self::ContainerName,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShorthandId {
    Overflow,
    Inset,
    InsetBlock,
    InsetInline,
    Margin,
    MarginBlock,
    MarginInline,
    Padding,
    PaddingBlock,
    PaddingInline,
    Border,
    BorderTop,
    BorderRight,
    BorderBottom,
    BorderLeft,
    BorderBlock,
    BorderBlockStart,
    BorderBlockEnd,
    BorderInline,
    BorderInlineStart,
    BorderInlineEnd,
    BorderWidth,
    BorderStyle,
    BorderColor,
    BorderRadius,
    Outline,
    Background,
    BackgroundPosition,
    Font,
    TextDecoration,
    ListStyle,
    Flex,
    FlexFlow,
    PlaceContent,
    PlaceItems,
    PlaceSelf,
    Gap,
    GridRow,
    GridColumn,
    GridArea,
    GridTemplate,
    Grid,
    Container,
}

impl ShorthandId {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        Some(match lower.as_str() {
            "overflow" => Self::Overflow,
            "inset" => Self::Inset,
            "inset-block" => Self::InsetBlock,
            "inset-inline" => Self::InsetInline,
            "margin" => Self::Margin,
            "margin-block" => Self::MarginBlock,
            "margin-inline" => Self::MarginInline,
            "padding" => Self::Padding,
            "padding-block" => Self::PaddingBlock,
            "padding-inline" => Self::PaddingInline,
            "border" => Self::Border,
            "border-top" => Self::BorderTop,
            "border-right" => Self::BorderRight,
            "border-bottom" => Self::BorderBottom,
            "border-left" => Self::BorderLeft,
            "border-block" => Self::BorderBlock,
            "border-block-start" => Self::BorderBlockStart,
            "border-block-end" => Self::BorderBlockEnd,
            "border-inline" => Self::BorderInline,
            "border-inline-start" => Self::BorderInlineStart,
            "border-inline-end" => Self::BorderInlineEnd,
            "border-width" => Self::BorderWidth,
            "border-style" => Self::BorderStyle,
            "border-color" => Self::BorderColor,
            "border-radius" => Self::BorderRadius,
            "outline" => Self::Outline,
            "background" => Self::Background,
            "background-position" => Self::BackgroundPosition,
            "font" => Self::Font,
            "text-decoration" => Self::TextDecoration,
            "list-style" => Self::ListStyle,
            "flex" => Self::Flex,
            "flex-flow" => Self::FlexFlow,
            "place-content" => Self::PlaceContent,
            "place-items" => Self::PlaceItems,
            "place-self" => Self::PlaceSelf,
            "gap" | "grid-gap" => Self::Gap,
            "grid-row" => Self::GridRow,
            "grid-column" => Self::GridColumn,
            "grid-area" => Self::GridArea,
            "grid-template" => Self::GridTemplate,
            "grid" => Self::Grid,
            "container" => Self::Container,
            _ => return None,
        })
    }

    pub(crate) fn longhands(self) -> &'static [PropertyId] {
        use PropertyId::*;
        match self {
            Self::Overflow => &[OverflowX, OverflowY],
            Self::Inset => &[Top, Right, Bottom, Left],
            Self::InsetBlock => &[Top, Bottom],
            Self::InsetInline => &[InsetInlineStart, InsetInlineEnd],
            Self::Margin => &[MarginTop, MarginRight, MarginBottom, MarginLeft],
            Self::MarginBlock => &[MarginTop, MarginBottom],
            Self::MarginInline => &[MarginInlineStart, MarginInlineEnd],
            Self::Padding => &[PaddingTop, PaddingRight, PaddingBottom, PaddingLeft],
            Self::PaddingBlock => &[PaddingTop, PaddingBottom],
            Self::PaddingInline => &[PaddingInlineStart, PaddingInlineEnd],
            Self::Border => &[
                BorderTopWidth, BorderRightWidth, BorderBottomWidth, BorderLeftWidth,
                BorderTopStyle, BorderRightStyle, BorderBottomStyle, BorderLeftStyle,
                BorderTopColor, BorderRightColor, BorderBottomColor, BorderLeftColor,
            ],
            Self::BorderTop | Self::BorderBlockStart => &[BorderTopWidth, BorderTopStyle, BorderTopColor],
            Self::BorderRight => &[BorderRightWidth, BorderRightStyle, BorderRightColor],
            Self::BorderBottom | Self::BorderBlockEnd => &[BorderBottomWidth, BorderBottomStyle, BorderBottomColor],
            Self::BorderLeft => &[BorderLeftWidth, BorderLeftStyle, BorderLeftColor],
            Self::BorderBlock => &[
                BorderTopWidth, BorderBottomWidth, BorderTopStyle, BorderBottomStyle,
                BorderTopColor, BorderBottomColor,
            ],
            Self::BorderInline => &[
                BorderInlineStartWidth, BorderInlineEndWidth, BorderInlineStartStyle,
                BorderInlineEndStyle, BorderInlineStartColor, BorderInlineEndColor,
            ],
            Self::BorderInlineStart => &[BorderInlineStartWidth, BorderInlineStartStyle, BorderInlineStartColor],
            Self::BorderInlineEnd => &[BorderInlineEndWidth, BorderInlineEndStyle, BorderInlineEndColor],
            Self::BorderWidth => &[BorderTopWidth, BorderRightWidth, BorderBottomWidth, BorderLeftWidth],
            Self::BorderStyle => &[BorderTopStyle, BorderRightStyle, BorderBottomStyle, BorderLeftStyle],
            Self::BorderColor => &[BorderTopColor, BorderRightColor, BorderBottomColor, BorderLeftColor],
            Self::BorderRadius => &[
                BorderTopLeftRadius, BorderTopRightRadius, BorderBottomRightRadius,
                BorderBottomLeftRadius,
            ],
            Self::Outline => &[OutlineWidth, OutlineStyle, OutlineColor],
            Self::Background => &[
                BackgroundColor, BackgroundImage, BackgroundSize, BackgroundPositionX,
                BackgroundPositionY, BackgroundRepeat, BackgroundClip, BackgroundOrigin,
                BackgroundAttachment,
            ],
            Self::BackgroundPosition => &[BackgroundPositionX, BackgroundPositionY],
            Self::Font => &[FontStyle, FontWeight, FontSize, LineHeight, FontFamily],
            Self::TextDecoration => &[
                TextDecorationLine, TextDecorationColor, TextDecorationStyle,
                TextDecorationThickness,
            ],
            Self::ListStyle => &[ListStyleType],
            Self::Flex => &[FlexGrow, FlexShrink, FlexBasis],
            Self::FlexFlow => &[FlexDirection, FlexWrap],
            Self::PlaceContent => &[AlignContent, JustifyContent],
            Self::PlaceItems => &[AlignItems, JustifyItems],
            Self::PlaceSelf => &[AlignSelf, JustifySelf],
            Self::Gap => &[RowGap, ColumnGap],
            Self::GridRow => &[GridRowStart, GridRowEnd],
            Self::GridColumn => &[GridColumnStart, GridColumnEnd],
            Self::GridArea => &[GridRowStart, GridColumnStart, GridRowEnd, GridColumnEnd],
            Self::GridTemplate => &[GridTemplateRows, GridTemplateColumns, GridTemplateAreas],
            Self::Grid => &[
                GridTemplateRows, GridTemplateColumns, GridTemplateAreas, GridAutoFlow,
                GridAutoRows, GridAutoColumns,
            ],
            Self::Container => &[ContainerName, ContainerType],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CssWide {
    Initial,
    Inherit,
    Unset,
    Revert,
    RevertLayer,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SizeSpec {
    Auto,
    Content,
    Fit(LengthExpr),
    Stretch(LengthExpr),
    MinContent,
    MaxContent,
    FitContent,
    Len(LengthExpr),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MaxSizeSpec {
    None,
    MinContent,
    MaxContent,
    FitContent,
    Len(LengthExpr),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FontSizeSpec {
    Len(LengthExpr),
    AbsPx(f32),
    Smaller,
    Larger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FontWeightSpec {
    Num(u16),
    Bolder,
    Lighter,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LineHeightSpec {
    Normal,
    Number(f32),
    Len(LengthExpr),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum VerticalAlignSpec {
    Baseline,
    Sub,
    Super,
    Top,
    TextTop,
    Middle,
    Bottom,
    TextBottom,
    Len(LengthExpr),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ColorStopSpec {
    pub(crate) color: CssColor,
    pub(crate) pos: Option<LengthExpr>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RadialSizeSpec {
    Extent(RadialExtent),
    CircleRadius(LengthExpr),
    EllipseRadii(LengthExpr, LengthExpr),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BgImageSpec {
    None,
    Url(String),
    Linear {
        dir: LinearDirection,
        stops: Vec<ColorStopSpec>,
        repeating: bool,
    },
    Radial {
        stops: Vec<ColorStopSpec>,
        circle: bool,
        size: RadialSizeSpec,
        center: (LengthExpr, LengthExpr),
        repeating: bool,
    },
    Conic {
        from_angle: f32,
        center: (LengthExpr, LengthExpr),
        stops: Vec<ColorStopSpec>,
        repeating: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ShapeRadiusSpec {
    Length(LengthExpr),
    ClosestSide,
    FarthestSide,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ClipPathSpec {
    Inset {
        top: LengthExpr,
        right: LengthExpr,
        bottom: LengthExpr,
        left: LengthExpr,
        radius: [LengthExpr; 4],
        box_: GeometryBox,
    },
    Circle {
        radius: ShapeRadiusSpec,
        center: (LengthExpr, LengthExpr),
        box_: GeometryBox,
    },
    Ellipse {
        rx: ShapeRadiusSpec,
        ry: ShapeRadiusSpec,
        center: (LengthExpr, LengthExpr),
        box_: GeometryBox,
    },
    Polygon {
        fill_rule: ClipFillRule,
        points: Vec<(LengthExpr, LengthExpr)>,
        box_: GeometryBox,
    },
    BoxOnly(GeometryBox),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FilterOpSpec {
    Blur(LengthExpr),
    Brightness(f32),
    Contrast(f32),
    Grayscale(f32),
    Sepia(f32),
    Saturate(f32),
    HueRotate(f32),
    Invert(f32),
    Opacity(f32),
    DropShadow {
        dx: LengthExpr,
        dy: LengthExpr,
        blur: LengthExpr,
        color: CssColor,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutlineStyleSpec {
    Style(BorderStyle),
    Auto,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BgSizeSpec {
    Auto,
    Cover,
    Contain,
    Fixed(Option<LengthExpr>, Option<LengthExpr>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShadowSpec {
    pub(crate) dx: LengthExpr,
    pub(crate) dy: LengthExpr,
    pub(crate) blur: LengthExpr,
    pub(crate) spread: LengthExpr,
    pub(crate) color: CssColor,
    pub(crate) inset: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TrackSpec {
    Len(LengthExpr),
    Fr(f32),
    Auto,
    MinContent,
    MaxContent,
    MinMaxFr(SizeSpec, f32),
    MinMaxLen(SizeSpec, SizeSpec),
    FitContent(LengthExpr),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GridTrackSpec {
    /// Names for the line at this point, `[a b]`.
    Names(Vec<String>),
    One(TrackSpec),
    Repeat(u16, Vec<TrackSpec>),
    Pattern { count: anvil_types::GridRepeatCount, tracks: Vec<TrackSpec>, lines: Vec<(u16, String)> },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TransformOp {
    Translate(LengthExpr, LengthExpr),
    Scale(f32, f32),
    Rotate(f32),
    Skew(f32, f32),
    Matrix([f32; 6]),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ContentPart {
    Str(String),
    Attr(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ContentSpec {
    None,
    Parts(Vec<ContentPart>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContainerTypeSpec {
    Normal,
    InlineSize,
    Size,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SpecifiedValue {
    Display(Display),
    Position(Position),
    Float(Float),
    Clear(Clear),
    BoxSizing(BoxSizing),
    Overflow(Overflow),
    Visibility(Visibility),
    Number(f32),
    ZIndex(Option<i32>),
    Size(SizeSpec),
    MaxSize(MaxSizeSpec),
    AspectRatio(Option<f32>),
    Length(LengthExpr),
    LengthOrAuto(Option<LengthExpr>),
    BorderStyle(BorderStyle),
    Color(CssColor),
    BgImages(Vec<BgImageSpec>),
    BgSizes(Vec<BgSizeSpec>),
    BgPosList(Vec<LengthExpr>),
    BgRepeats(Vec<(bool, bool)>),
    BgBoxes(Vec<BackgroundBox>),
    BgAttachments(Vec<BackgroundAttachment>),
    ClipPath(Option<ClipPathSpec>),
    Filters(Vec<FilterOpSpec>),
    BlendMode(BlendMode),
    OutlineStyle(OutlineStyleSpec),
    PosPair(LengthExpr, LengthExpr),
    Shadows(Vec<ShadowSpec>),
    FontFamilies(Vec<String>),
    FontSize(FontSizeSpec),
    FontWeight(FontWeightSpec),
    Bool(bool),
    LineHeight(LineHeightSpec),
    TextAlign(TextAlign),
    TextTransform(TextTransform),
    WhiteSpace(WhiteSpace),
    VerticalAlign(VerticalAlignSpec),
    TextDecoration { underline: bool, line_through: bool, overline: bool },
    TextDecorationStyle(TextDecorationStyle),
    OptColor(Option<CssColor>),
    StringVal(String),
    FlexDirection(FlexDirection),
    FlexWrap(FlexWrap),
    Int(i32),
    Align(Align),
    GridTracks(Vec<GridTrackSpec>),
    Tracks(Vec<TrackSpec>),
    GridAreas(Vec<Vec<String>>),
    GridAutoFlow { column: bool, dense: bool },
    GridLine(GridLine),
    ObjectFit(ObjectFit),
    Transform(Option<Vec<TransformOp>>),
    TransformOrigin(LengthExpr, LengthExpr),
    BorderSpacing(LengthExpr, LengthExpr),
    Content(ContentSpec),
    ContainerType(ContainerTypeSpec),
    ContainerName(Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LonghandValue {
    Wide(CssWide),
    Specified(SpecifiedValue),
    /// Unparsed value containing `var(...)`; resolved after custom properties cascade.
    RawVar { raw: String, base_url: String },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CustomValue {
    Wide(CssWide),
    Raw(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Declaration {
    Longhand {
        prop: PropertyId,
        value: LonghandValue,
        important: bool,
    },
    Custom {
        name: String,
        value: CustomValue,
        important: bool,
    },
    VarShorthand {
        shorthand: ShorthandId,
        raw: String,
        base_url: String,
        important: bool,
    },
}
