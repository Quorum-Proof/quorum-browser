use anvil_types::*;

const MAX_DEPTH: usize = 64;
const EPS: f64 = 1e-4;

/// Media Queries Level 4 Kleene 3-valued logic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tri {
    True,
    False,
    Unknown,
}

impl Tri {
    fn from_bool(b: bool) -> Self {
        if b { Tri::True } else { Tri::False }
    }

    fn not(self) -> Self {
        match self {
            Tri::True => Tri::False,
            Tri::False => Tri::True,
            Tri::Unknown => Tri::Unknown,
        }
    }

    fn and(self, other: Self) -> Self {
        match (self, other) {
            (Tri::False, _) | (_, Tri::False) => Tri::False,
            (Tri::True, Tri::True) => Tri::True,
            _ => Tri::Unknown,
        }
    }

    fn or(self, other: Self) -> Self {
        match (self, other) {
            (Tri::True, _) | (_, Tri::True) => Tri::True,
            (Tri::False, Tri::False) => Tri::False,
            _ => Tri::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CmpOp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
}

impl CmpOp {
    fn eval(self, lhs: f64, rhs: f64) -> bool {
        match self {
            CmpOp::Lt => lhs < rhs - EPS,
            CmpOp::Le => lhs <= rhs + EPS,
            CmpOp::Gt => lhs > rhs + EPS,
            CmpOp::Ge => lhs >= rhs - EPS,
            CmpOp::Eq => (lhs - rhs).abs() <= EPS,
        }
    }

    fn flip(self) -> Self {
        match self {
            CmpOp::Lt => CmpOp::Gt,
            CmpOp::Le => CmpOp::Ge,
            CmpOp::Gt => CmpOp::Lt,
            CmpOp::Ge => CmpOp::Le,
            CmpOp::Eq => CmpOp::Eq,
        }
    }

    fn is_less(self) -> bool {
        matches!(self, CmpOp::Lt | CmpOp::Le)
    }

    fn is_greater(self) -> bool {
        matches!(self, CmpOp::Gt | CmpOp::Ge)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Number(f64),
    Dimension(f64, String),
    Colon,
    Slash,
    LParen,
    RParen,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Comma,
    Other,
}

fn tokenize(input: &str) -> Option<Vec<Tok>> {
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    let mut paren_balance: i32 = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0C) {
            i += 1;
            continue;
        }
        // Comments
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < bytes.len() {
                if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        match b {
            b':' => {
                out.push(Tok::Colon);
                i += 1;
            }
            b'/' => {
                out.push(Tok::Slash);
                i += 1;
            }
            b',' => {
                out.push(Tok::Comma);
                i += 1;
            }
            b'(' => {
                paren_balance += 1;
                if paren_balance as usize > MAX_DEPTH * 2 {
                    return None;
                }
                out.push(Tok::LParen);
                i += 1;
            }
            b')' => {
                paren_balance -= 1;
                if paren_balance < 0 {
                    return None;
                }
                out.push(Tok::RParen);
                i += 1;
            }
            b'<' => {
                if bytes.get(i + 1) == Some(&b'=') {
                    out.push(Tok::Le);
                    i += 2;
                } else {
                    out.push(Tok::Lt);
                    i += 1;
                }
            }
            b'>' => {
                if bytes.get(i + 1) == Some(&b'=') {
                    out.push(Tok::Ge);
                    i += 2;
                } else {
                    out.push(Tok::Gt);
                    i += 1;
                }
            }
            b'=' => {
                out.push(Tok::Eq);
                i += 1;
            }
            _ if starts_number(bytes, i) => {
                let (num, next) = read_number(input, i)?;
                i = next;
                if i < bytes.len() && starts_ident(bytes, i) {
                    let (unit, next2) = read_ident(input, i);
                    i = next2;
                    out.push(Tok::Dimension(num, unit.to_ascii_lowercase()));
                } else {
                    out.push(Tok::Number(num));
                }
            }
            _ if starts_ident(bytes, i) => {
                let (ident, next) = read_ident(input, i);
                i = next;
                out.push(Tok::Ident(ident.to_ascii_lowercase()));
            }
            _ => {
                out.push(Tok::Other);
                i += 1;
            }
        }
    }

    if paren_balance != 0 {
        return None;
    }
    Some(out)
}

fn starts_number(bytes: &[u8], i: usize) -> bool {
    let Some(&b0) = bytes.get(i) else { return false };
    if b0.is_ascii_digit() {
        return true;
    }
    if b0 == b'.' {
        return bytes.get(i + 1).is_some_and(|b| b.is_ascii_digit());
    }
    if b0 == b'+' || b0 == b'-' {
        return match bytes.get(i + 1) {
            Some(b) if b.is_ascii_digit() => true,
            Some(b'.') => bytes.get(i + 2).is_some_and(|b| b.is_ascii_digit()),
            _ => false,
        };
    }
    false
}

fn read_number(input: &str, start: usize) -> Option<(f64, usize)> {
    let bytes = input.as_bytes();
    let mut i = start;
    if matches!(bytes.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    while bytes.get(i).is_some_and(|b| b.is_ascii_digit()) {
        i += 1;
    }
    if bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(|b| b.is_ascii_digit()) {
        i += 1;
        while bytes.get(i).is_some_and(|b| b.is_ascii_digit()) {
            i += 1;
        }
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(bytes.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if bytes.get(j).is_some_and(|b| b.is_ascii_digit()) {
            i = j;
            while bytes.get(i).is_some_and(|b| b.is_ascii_digit()) {
                i += 1;
            }
        }
    }
    let val: f64 = input[start..i].parse().ok()?;
    if !val.is_finite() {
        return None;
    }
    Some((val, i))
}

fn starts_ident(bytes: &[u8], i: usize) -> bool {
    let Some(&b0) = bytes.get(i) else { return false };
    if b0.is_ascii_alphabetic() || b0 == b'_' || b0 >= 0x80 {
        return true;
    }
    if b0 == b'-' {
        return bytes.get(i + 1).is_some_and(|&b1| {
            b1.is_ascii_alphabetic() || b1 == b'_' || b1 == b'-' || b1 >= 0x80
        });
    }
    false
}

fn read_ident(input: &str, start: usize) -> (&str, usize) {
    let bytes = input.as_bytes();
    let mut i = start;
    while let Some(&b) = bytes.get(i) {
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b >= 0x80 {
            i += 1;
        } else {
            break;
        }
    }
    (&input[start..i], i)
}

/// Splits top-level comma-separated media queries.
fn split_top_level_commas(tokens: &[Tok]) -> Vec<&[Tok]> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (i, t) in tokens.iter().enumerate() {
        match t {
            Tok::LParen => depth += 1,
            Tok::RParen => depth = depth.saturating_sub(1),
            Tok::Comma if depth == 0 => {
                out.push(&tokens[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&tokens[start..]);
    out
}

pub fn media_matches(query: &str, view: Viewport) -> bool {
    let Some(tokens) = tokenize(query) else {
        // Fallback: if one comma-separated clause has broken parens, split raw commas and try each.
        return split_raw_commas(query).into_iter().any(|part| {
            if part.trim().is_empty() {
                return false;
            }
            tokenize(part).is_some_and(|toks| !toks.is_empty() && eval_single_query(&toks, view))
        });
    };
    if tokens.is_empty() {
        // Empty media query list matches everything (equivalent to `all`).
        return true;
    }
    split_top_level_commas(&tokens)
        .into_iter()
        .any(|q| !q.is_empty() && eval_single_query(q, view))
}

fn split_raw_commas(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

struct Eval<'a> {
    toks: &'a [Tok],
    pos: usize,
    view: Viewport,
    depth: usize,
}

impl<'a> Eval<'a> {
    fn new(toks: &'a [Tok], view: Viewport) -> Self {
        Self { toks, pos: 0, view, depth: 0 }
    }

    fn peek(&self) -> Option<&'a Tok> {
        self.toks.get(self.pos)
    }

    fn eof(&self) -> bool {
        self.pos >= self.toks.len()
    }

    fn is_ident(&self, kw: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(s)) if s == kw)
    }

    fn eval_query(&mut self) -> Option<Tri> {
        // Form 1: `<media-condition>` starting with `(` or `not (`
        if matches!(self.peek(), Some(Tok::LParen))
            || (self.is_ident("not") && matches!(self.toks.get(self.pos + 1), Some(Tok::LParen)))
        {
            let v = self.eval_condition(true)?;
            return if self.eof() { Some(v) } else { None };
        }

        // Form 2: `[not | only]? <media-type> [and <media-condition-without-or>]?`
        let mut negate = false;
        if self.is_ident("not") {
            negate = true;
            self.pos += 1;
        } else if self.is_ident("only") {
            self.pos += 1;
        }

        let media_type = match self.peek() {
            Some(Tok::Ident(s)) => {
                if matches!(s.as_str(), "only" | "not" | "and" | "or" | "layer") {
                    return None;
                }
                self.pos += 1;
                s.as_str()
            }
            _ => return None,
        };

        let mut val = eval_media_type(media_type);
        if self.is_ident("and") {
            self.pos += 1;
            let cond = self.eval_condition(false)?;
            val = val.and(cond);
        }
        if !self.eof() {
            return None;
        }
        Some(if negate { val.not() } else { val })
    }

    fn eval_condition(&mut self, allow_or: bool) -> Option<Tri> {
        if self.is_ident("not") {
            self.pos += 1;
            let inner = self.eval_in_parens()?;
            return Some(inner.not());
        }

        let mut acc = self.eval_in_parens()?;
        let mut op: Option<&str> = None;

        while let Some(Tok::Ident(kw)) = self.peek() {
            let kw = kw.as_str();
            if kw == "and" || (allow_or && kw == "or") {
                if let Some(prev) = op {
                    if prev != kw {
                        // Mixing `and` and `or` at the same level is invalid in MQ4.
                        return None;
                    }
                } else {
                    op = Some(kw);
                }
                self.pos += 1;
                let rhs = self.eval_in_parens()?;
                acc = if kw == "and" { acc.and(rhs) } else { acc.or(rhs) };
            } else {
                break;
            }
        }
        Some(acc)
    }

    fn eval_in_parens(&mut self) -> Option<Tri> {
        if self.depth >= MAX_DEPTH {
            return None;
        }
        if !matches!(self.peek(), Some(Tok::LParen)) {
            return None;
        }
        // Find the matching closing paren so malformed features degrade cleanly to `Unknown`.
        let open_pos = self.pos;
        let close_pos = find_matching_rparen(self.toks, open_pos)?;
        let inner = &self.toks[open_pos + 1..close_pos];
        self.pos = close_pos + 1;

        if inner.is_empty() {
            return Some(Tri::Unknown);
        }

        // Parenthesized condition: `((...) ...)` or `(not (...))`
        if matches!(inner.first(), Some(Tok::LParen))
            || (matches!(inner.first(), Some(Tok::Ident(s)) if s == "not")
                && matches!(inner.get(1), Some(Tok::LParen)))
        {
            let mut sub = Eval { toks: inner, pos: 0, view: self.view, depth: self.depth + 1 };
            return match sub.eval_condition(true) {
                Some(v) if sub.eof() => Some(v),
                _ => Some(Tri::Unknown),
            };
        }

        // Otherwise evaluate as a media feature (`plain`, `boolean`, or `range`).
        Some(eval_feature(inner, self.view))
    }
}

fn find_matching_rparen(toks: &[Tok], open_pos: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, t) in toks.iter().enumerate().skip(open_pos) {
        match t {
            Tok::LParen => depth += 1,
            Tok::RParen => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn eval_single_query(toks: &[Tok], view: Viewport) -> bool {
    let mut ev = Eval::new(toks, view);
    matches!(ev.eval_query(), Some(Tri::True))
}

fn eval_media_type(name: &str) -> Tri {
    match name {
        "all" | "screen" => Tri::True,
        _ => Tri::False,
    }
}

fn tok_cmp(t: &Tok) -> Option<CmpOp> {
    match t {
        Tok::Lt => Some(CmpOp::Lt),
        Tok::Le => Some(CmpOp::Le),
        Tok::Gt => Some(CmpOp::Gt),
        Tok::Ge => Some(CmpOp::Ge),
        Tok::Eq => Some(CmpOp::Eq),
        _ => None,
    }
}

fn eval_feature(toks: &[Tok], view: Viewport) -> Tri {
    // 1. Boolean context: `(feature)`
    if toks.len() == 1 {
        return match &toks[0] {
            Tok::Ident(name) => eval_boolean_feature(name, view),
            _ => Tri::Unknown,
        };
    }

    // 2. Plain `name : value`
    if let (Some(Tok::Ident(name)), Some(Tok::Colon)) = (toks.first(), toks.get(1)) {
        return eval_plain_feature(name, &toks[2..], view);
    }

    // 3. Range syntax:
    //    - `name <op> val`
    //    - `val <op> name`
    //    - `val1 <op1> name <op2> val2`
    let ops: Vec<(usize, CmpOp)> =
        toks.iter().enumerate().filter_map(|(i, t)| tok_cmp(t).map(|op| (i, op))).collect();

    if ops.len() == 1 {
        let (idx, op) = ops[0];
        let lhs = &toks[..idx];
        let rhs = &toks[idx + 1..];
        if lhs.len() == 1 {
            if let Tok::Ident(name) = &lhs[0] {
                if !is_min_max_prefixed(name) {
                    return eval_range_cmp(name, op, rhs, view);
                }
            }
        }
        if rhs.len() == 1 {
            if let Tok::Ident(name) = &rhs[0] {
                if !is_min_max_prefixed(name) {
                    return eval_range_cmp(name, op.flip(), lhs, view);
                }
            }
        }
        return Tri::Unknown;
    }

    if ops.len() == 2 {
        let (i1, op1) = ops[0];
        let (i2, op2) = ops[1];
        // Double comparison requires both operators to point the same direction (no `=`, no mixed).
        let same_dir = (op1.is_less() && op2.is_less()) || (op1.is_greater() && op2.is_greater());
        if !same_dir || i2 != i1 + 2 {
            return Tri::Unknown;
        }
        let Tok::Ident(name) = &toks[i1 + 1] else {
            return Tri::Unknown;
        };
        if is_min_max_prefixed(name) {
            return Tri::Unknown;
        }
        let v1 = &toks[..i1];
        let v2 = &toks[i2 + 1..];
        // `v1 op1 name op2 v2` <=> `(name op1.flip() v1) AND (name op2 v2)`
        let a = eval_range_cmp(name, op1.flip(), v1, view);
        let b = eval_range_cmp(name, op2, v2, view);
        return a.and(b);
    }

    Tri::Unknown
}

fn is_min_max_prefixed(name: &str) -> bool {
    name.starts_with("min-") || name.starts_with("max-")
}

fn eval_boolean_feature(name: &str, view: Viewport) -> Tri {
    match name {
        "width" | "device-width" => Tri::from_bool(view.width > 0.0),
        "height" | "device-height" => Tri::from_bool(view.height > 0.0),
        "aspect-ratio" | "device-aspect-ratio" => {
            Tri::from_bool(view.width > 0.0 && view.height > 0.0)
        }
        "orientation" => Tri::True,
        "resolution" => Tri::from_bool(view.scale > 0.0),
        "prefers-color-scheme" => Tri::True, // `light` is non-none
        "prefers-reduced-motion" => Tri::False, // `no-preference` is false in boolean context
        "hover" | "any-hover" => Tri::True, // `hover`
        "pointer" | "any-pointer" => Tri::True, // `fine`
        "color" => Tri::True, // 8-bit
        "monochrome" => Tri::False, // 0
        _ => Tri::Unknown,
    }
}

fn eval_plain_feature(name: &str, val: &[Tok], view: Viewport) -> Tri {
    if val.is_empty() {
        return Tri::Unknown;
    }
    if let Some(base) = name.strip_prefix("min-") {
        return eval_range_cmp(base, CmpOp::Ge, val, view);
    }
    if let Some(base) = name.strip_prefix("max-") {
        return eval_range_cmp(base, CmpOp::Le, val, view);
    }
    match name {
        "width" | "device-width" | "height" | "device-height" | "resolution" | "aspect-ratio"
        | "device-aspect-ratio" | "color" | "monochrome" => {
            eval_range_cmp(name, CmpOp::Eq, val, view)
        }
        "orientation" => match val {
            [Tok::Ident(s)] if s == "portrait" => Tri::from_bool(view.height >= view.width),
            [Tok::Ident(s)] if s == "landscape" => Tri::from_bool(view.width > view.height),
            _ => Tri::Unknown,
        },
        "prefers-color-scheme" => match val {
            [Tok::Ident(s)] if s == "light" => Tri::True,
            [Tok::Ident(s)] if s == "dark" => Tri::False,
            _ => Tri::Unknown,
        },
        "prefers-reduced-motion" => match val {
            [Tok::Ident(s)] if s == "no-preference" => Tri::True,
            [Tok::Ident(s)] if s == "reduce" => Tri::False,
            _ => Tri::Unknown,
        },
        "hover" | "any-hover" => match val {
            [Tok::Ident(s)] if s == "hover" => Tri::True,
            [Tok::Ident(s)] if s == "none" => Tri::False,
            _ => Tri::Unknown,
        },
        "pointer" | "any-pointer" => match val {
            [Tok::Ident(s)] if s == "fine" => Tri::True,
            [Tok::Ident(s)] if s == "coarse" || s == "none" => Tri::False,
            _ => Tri::Unknown,
        },
        _ => Tri::Unknown,
    }
}

fn eval_range_cmp(name: &str, op: CmpOp, val: &[Tok], view: Viewport) -> Tri {
    match name {
        "width" | "device-width" => match parse_length_px(val) {
            Some(px) => Tri::from_bool(op.eval(view.width as f64, px)),
            None => Tri::Unknown,
        },
        "height" | "device-height" => match parse_length_px(val) {
            Some(px) => Tri::from_bool(op.eval(view.height as f64, px)),
            None => Tri::Unknown,
        },
        "resolution" => match parse_resolution_dppx(val) {
            Some(dppx) => Tri::from_bool(op.eval(view.scale as f64, dppx)),
            None => Tri::Unknown,
        },
        "aspect-ratio" | "device-aspect-ratio" => {
            if view.height <= 0.0 {
                return Tri::False;
            }
            match parse_ratio(val) {
                Some(r) => Tri::from_bool(op.eval(view.width as f64 / view.height as f64, r)),
                None => Tri::Unknown,
            }
        }
        "color" => match parse_nonneg_int(val) {
            Some(n) => Tri::from_bool(op.eval(8.0, n)),
            None => Tri::Unknown,
        },
        "monochrome" => match parse_nonneg_int(val) {
            Some(n) => Tri::from_bool(op.eval(0.0, n)),
            None => Tri::Unknown,
        },
        _ => Tri::Unknown,
    }
}

fn parse_length_px(toks: &[Tok]) -> Option<f64> {
    match toks {
        [Tok::Number(n)] if *n == 0.0 => Some(0.0),
        [Tok::Dimension(n, unit)] => {
            let factor = match unit.as_str() {
                "px" => 1.0,
                "em" | "rem" => 16.0,
                "in" => 96.0,
                "cm" => 96.0 / 2.54,
                "mm" => 96.0 / 25.4,
                "q" => 96.0 / 101.6,
                "pt" => 96.0 / 72.0,
                "pc" => 96.0 / 6.0,
                _ => return None,
            };
            Some(*n * factor)
        }
        _ => None,
    }
}

fn parse_resolution_dppx(toks: &[Tok]) -> Option<f64> {
    match toks {
        [Tok::Dimension(n, unit)] if *n >= 0.0 => match unit.as_str() {
            "dppx" | "x" => Some(*n),
            "dpi" => Some(*n / 96.0),
            "dpcm" => Some(*n * 2.54 / 96.0),
            _ => None,
        },
        _ => None,
    }
}

fn parse_ratio(toks: &[Tok]) -> Option<f64> {
    match toks {
        [Tok::Number(a), Tok::Slash, Tok::Number(b)] if *a >= 0.0 && *b > 0.0 => Some(*a / *b),
        [Tok::Number(a)] if *a >= 0.0 => Some(*a),
        _ => None,
    }
}

fn parse_nonneg_int(toks: &[Tok]) -> Option<f64> {
    match toks {
        [Tok::Number(n)] if *n >= 0.0 && n.fract() == 0.0 => Some(*n),
        _ => None,
    }
}
