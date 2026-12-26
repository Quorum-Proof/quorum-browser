use anvil_types::Pseudo;

/// Specificity (id, class/attr/pseudo-class, type/pseudo-element), packed as 0x00_AA_BB_CC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) struct Specificity {
    pub id: u32,
    pub class: u32,
    pub tag: u32,
}

impl Specificity {
    pub const ZERO: Self = Self { id: 0, class: 0, tag: 0 };
    pub const ID: Self = Self { id: 1, class: 0, tag: 0 };
    pub const CLASS: Self = Self { id: 0, class: 1, tag: 0 };
    pub const TAG: Self = Self { id: 0, class: 0, tag: 1 };

    pub fn add(self, other: Self) -> Self {
        Self {
            id: self.id.saturating_add(other.id),
            class: self.class.saturating_add(other.class),
            tag: self.tag.saturating_add(other.tag),
        }
    }

    pub fn max(self, other: Self) -> Self {
        if self >= other { self } else { other }
    }

    pub fn pack(self) -> u32 {
        (self.id.min(0xFF) << 16) | (self.class.min(0xFF) << 8) | self.tag.min(0xFF)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Combinator {
    Descendant,
    Child,
    NextSibling,
    SubsequentSibling,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NsMatch {
    Any,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AttrOp {
    Exists,
    Equals,
    Includes, // ~=
    DashMatch, // |=
    Prefix, // ^=
    Suffix, // $=
    Substring, // *=
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaseFlag {
    Default,
    Insensitive,
    Sensitive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttrSelector {
    pub ns: NsMatch,
    pub name: String,
    pub op: AttrOp,
    pub value: String,
    pub case: CaseFlag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AnPlusB {
    pub a: i64,
    pub b: i64,
}

impl AnPlusB {
    /// Returns true if 1-based index `idx >= 1` matches `a*n + b` for some integer `n >= 0`.
    pub fn matches(self, idx: usize) -> bool {
        let idx = idx as i128;
        let a = self.a as i128;
        let b = self.b as i128;
        if a == 0 {
            idx == b
        } else if a > 0 {
            let diff = idx - b;
            diff >= 0 && diff % a == 0
        } else {
            let diff = b - idx;
            diff >= 0 && diff % (-a) == 0
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RelativeSelector {
    pub combinator: Combinator,
    pub selector: ComplexSelector,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PseudoClass {
    Is(Vec<ComplexSelector>),
    Where(Vec<ComplexSelector>),
    Not(Vec<ComplexSelector>),
    Has { id: u32, items: Vec<RelativeSelector> },
    NthChild(AnPlusB, Option<Vec<ComplexSelector>>),
    NthLastChild(AnPlusB, Option<Vec<ComplexSelector>>),
    NthOfType(AnPlusB),
    NthLastOfType(AnPlusB),
    Root,
    Empty,
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    OnlyOfType,
    Checked,
    Disabled,
    Enabled,
    Required,
    Optional,
    ReadOnly,
    ReadWrite,
    PlaceholderShown,
    Link,
    AnyLink,
    Visited,
    Hover,
    Focus,
    FocusVisible,
    FocusWithin,
    Active,
    Target,
    Lang(Vec<String>),
    Heading(u8),
    Open,
    Dir(String),
    Defined,
    Scope,
    Host(Option<Box<CompoundSelector>>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SimpleSelector {
    Universal(NsMatch),
    Type(NsMatch, String),
    Id(String),
    Class(String),
    Attr(AttrSelector),
    PseudoClass(PseudoClass),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct CompoundSelector {
    pub simples: Vec<SimpleSelector>,
}

/// Complex selector stored left-to-right:
/// `parts[0] comb[0] parts[1] comb[1] ... parts[n]`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ComplexSelector {
    /// Unique id within a parsed selector tree for DP memoization.
    pub id: u32,
    pub parts: Vec<CompoundSelector>,
    pub combinators: Vec<Combinator>,
    pub pseudo: Option<Pseudo>,
}
