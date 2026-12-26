use anvil_types::{Error, ErrorKind, Pseudo, Result};

use super::ast::*;
use super::{Key, Selector, SelectorList};

const MAX_NESTING: usize = 64;

fn parse_err(msg: impl Into<String>) -> Error {
    Error::new(ErrorKind::Parse, msg)
}

pub(crate) fn is_css_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

fn is_hex(b: u8) -> bool {
    b.is_ascii_hexdigit()
}

fn hex_val(b: u8) -> u32 {
    match b {
        b'0'..=b'9' => (b - b'0') as u32,
        b'a'..=b'f' => (b - b'a' + 10) as u32,
        b'A'..=b'F' => (b - b'A' + 10) as u32,
        _ => 0,
    }
}

fn is_ident_start_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b >= 0x80
}

/// Fast validation for a plain ASCII CSS identifier (no escapes).
pub(crate) fn is_plain_ascii_ident(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let i = if bytes[0] == b'-' {
        if bytes.len() == 1 {
            return false;
        }
        if bytes[1] == b'-' || bytes[1].is_ascii_alphabetic() || bytes[1] == b'_' {
            2
        } else {
            return false;
        }
    } else if bytes[0].is_ascii_alphabetic() || bytes[0] == b'_' {
        1
    } else {
        return false;
    };
    bytes[i..].iter().all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    next_id: u32,
    depth: usize,
    in_has: bool,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, bytes: src.as_bytes(), pos: 0, next_id: 1, depth: 0, in_has: false }
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    fn eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    /// Skip whitespace and CSS comments; returns true if any whitespace (not just comments) was skipped.
    fn skip_ws_and_comments(&mut self) -> bool {
        let mut saw_ws = false;
        loop {
            while let Some(b) = self.peek() {
                if is_css_ws(b) {
                    saw_ws = true;
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.peek() == Some(b'/') && self.peek_at(1) == Some(b'*') {
                self.pos += 2;
                while self.pos < self.bytes.len() {
                    if self.bytes[self.pos] == b'*' && self.peek_at(1) == Some(b'/') {
                        self.pos += 2;
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
        saw_ws
    }

    /// Skip only CSS comments (without skipping whitespace).
    fn skip_comments(&mut self) {
        while self.peek() == Some(b'/') && self.peek_at(1) == Some(b'*') {
            self.pos += 2;
            while self.pos < self.bytes.len() {
                if self.bytes[self.pos] == b'*' && self.peek_at(1) == Some(b'/') {
                    self.pos += 2;
                    break;
                }
                self.pos += 1;
            }
        }
    }

    fn is_valid_escape_at(&self, idx: usize) -> bool {
        if self.bytes.get(idx) != Some(&b'\\') {
            return false;
        }
        match self.bytes.get(idx + 1) {
            None => false,
            Some(&b'\n' | &b'\r' | &0x0C) => false,
            Some(_) => true,
        }
    }

    fn starts_ident_at(&self, idx: usize) -> bool {
        let Some(&b0) = self.bytes.get(idx) else { return false };
        if is_ident_start_byte(b0) {
            return true;
        }
        if b0 == b'\\' {
            return self.is_valid_escape_at(idx);
        }
        if b0 == b'-' {
            return match self.bytes.get(idx + 1) {
                Some(&b1) if is_ident_start_byte(b1) || b1 == b'-' => true,
                Some(&b'\\') => self.is_valid_escape_at(idx + 1),
                _ => false,
            };
        }
        false
    }

    fn consume_char(&mut self) -> Option<char> {
        if self.pos >= self.bytes.len() {
            return None;
        }
        let ch = self.src[self.pos..].chars().next()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn consume_escape(&mut self) -> Result<char> {
        // Caller verified current byte is '\\'
        self.pos += 1;
        let Some(b) = self.peek() else {
            return Err(parse_err("unexpected EOF after backslash"));
        };
        if matches!(b, b'\n' | b'\r' | 0x0C) {
            return Err(parse_err("newline after backslash"));
        }
        if is_hex(b) {
            let mut val: u32 = 0;
            let mut count = 0;
            while count < 6 {
                match self.peek() {
                    Some(h) if is_hex(h) => {
                        val = (val << 4) | hex_val(h);
                        self.pos += 1;
                        count += 1;
                    }
                    _ => break,
                }
            }
            // Optional single whitespace after hex escape (\r\n counts as one).
            if let Some(ws) = self.peek() {
                if ws == b'\r' && self.peek_at(1) == Some(b'\n') {
                    self.pos += 2;
                } else if is_css_ws(ws) {
                    self.pos += 1;
                }
            }
            let ch = if val == 0 || val > 0x10FFFF || (0xD800..=0xDFFF).contains(&val) {
                '\u{FFFD}'
            } else {
                char::from_u32(val).unwrap_or('\u{FFFD}')
            };
            Ok(ch)
        } else {
            Ok(self.consume_char().unwrap_or('\u{FFFD}'))
        }
    }

    fn consume_ident(&mut self) -> Result<String> {
        if !self.starts_ident_at(self.pos) {
            return Err(parse_err("expected identifier"));
        }
        let mut out = String::new();
        while let Some(b) = self.peek() {
            if is_ident_byte(b) {
                if b < 0x80 {
                    out.push(b as char);
                    self.pos += 1;
                } else if let Some(ch) = self.consume_char() {
                    out.push(ch);
                }
            } else if b == b'\\' {
                if self.is_valid_escape_at(self.pos) {
                    out.push(self.consume_escape()?);
                } else {
                    return Err(parse_err("invalid escape in identifier"));
                }
            } else {
                break;
            }
        }
        Ok(out)
    }

    fn consume_string(&mut self) -> Result<String> {
        let quote = self.peek().ok_or_else(|| parse_err("expected string"))?;
        if quote != b'"' && quote != b'\'' {
            return Err(parse_err("expected quote"));
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let Some(b) = self.peek() else {
                return Err(parse_err("unterminated string"));
            };
            if b == quote {
                self.pos += 1;
                return Ok(out);
            }
            if matches!(b, b'\n' | b'\r' | 0x0C) {
                return Err(parse_err("unescaped newline in string"));
            }
            if b == b'\\' {
                match self.peek_at(1) {
                    None => return Err(parse_err("unterminated escape in string")),
                    Some(b'\r') => {
                        self.pos += if self.peek_at(2) == Some(b'\n') { 3 } else { 2 };
                    }
                    Some(b'\n' | 0x0C) => {
                        self.pos += 2;
                    }
                    Some(_) => {
                        out.push(self.consume_escape()?);
                    }
                }
            } else if b < 0x80 {
                out.push(b as char);
                self.pos += 1;
            } else if let Some(ch) = self.consume_char() {
                out.push(ch);
            }
        }
    }

    fn parse_selector_list(&mut self, allow_pseudo_el: bool) -> Result<Vec<ComplexSelector>> {
        let mut items = Vec::new();
        loop {
            self.skip_ws_and_comments();
            let sel = self.parse_complex_selector(allow_pseudo_el)?;
            items.push(sel);
            self.skip_ws_and_comments();
            if self.peek() == Some(b',') {
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(items)
    }

    fn parse_relative_selector_list(&mut self) -> Result<Vec<RelativeSelector>> {
        let mut items = Vec::new();
        loop {
            self.skip_ws_and_comments();
            let combinator = match self.peek() {
                Some(b'>') => {
                    self.pos += 1;
                    self.skip_ws_and_comments();
                    Combinator::Child
                }
                Some(b'+') => {
                    self.pos += 1;
                    self.skip_ws_and_comments();
                    Combinator::NextSibling
                }
                Some(b'~') => {
                    self.pos += 1;
                    self.skip_ws_and_comments();
                    Combinator::SubsequentSibling
                }
                _ => Combinator::Descendant,
            };
            let selector = self.parse_complex_selector(false)?;
            items.push(RelativeSelector { combinator, selector });
            self.skip_ws_and_comments();
            if self.peek() == Some(b',') {
                self.pos += 1;
            } else {
                break;
            }
        }
        Ok(items)
    }

    /// Consumes a balanced `(...)` group (opening `(` already consumed) and returns the inner slice.
    fn consume_balanced_paren_inner(&mut self) -> Result<&'a str> {
        let start = self.pos;
        let mut paren_depth: usize = 1;
        let mut bracket_depth: usize = 0;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            match b {
                b'/' if self.peek_at(1) == Some(b'*') => {
                    self.skip_comments();
                }
                b'"' | b'\'' => {
                    let _ = self.consume_string()?;
                }
                b'\\' => {
                    if !self.is_valid_escape_at(self.pos) {
                        return Err(parse_err("invalid escape"));
                    }
                    let _ = self.consume_escape()?;
                }
                b'(' => {
                    paren_depth += 1;
                    if paren_depth + bracket_depth > MAX_NESTING * 2 {
                        return Err(parse_err("nesting too deep"));
                    }
                    self.pos += 1;
                }
                b')' => {
                    paren_depth -= 1;
                    if paren_depth == 0 {
                        if bracket_depth != 0 {
                            return Err(parse_err("unclosed bracket before ')'"));
                        }
                        let end = self.pos;
                        self.pos += 1;
                        return Ok(&self.src[start..end]);
                    }
                    self.pos += 1;
                }
                b'[' => {
                    bracket_depth += 1;
                    if paren_depth + bracket_depth > MAX_NESTING * 2 {
                        return Err(parse_err("nesting too deep"));
                    }
                    self.pos += 1;
                }
                b']' => {
                    if bracket_depth == 0 {
                        return Err(parse_err("unmatched ']'"));
                    }
                    bracket_depth -= 1;
                    self.pos += 1;
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
        Err(parse_err("unclosed '('"))
    }

    /// Splits a balanced slice on top-level commas for `:is()` / `:where()` forgiving lists.
    fn split_top_level_commas(inner: &'a str) -> Vec<&'a str> {
        let mut out = Vec::new();
        let bytes = inner.as_bytes();
        let mut i = 0;
        let mut start = 0;
        let mut paren = 0usize;
        let mut bracket = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    i += 2;
                    while i < bytes.len() {
                        if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                }
                b'"' | b'\'' => {
                    let q = bytes[i];
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == b'\\' {
                            i = (i + 2).min(bytes.len());
                        } else if bytes[i] == q {
                            i += 1;
                            break;
                        } else {
                            i += 1;
                        }
                    }
                }
                b'\\' => {
                    i = (i + 2).min(bytes.len());
                }
                b'(' => {
                    paren += 1;
                    i += 1;
                }
                b')' => {
                    paren = paren.saturating_sub(1);
                    i += 1;
                }
                b'[' => {
                    bracket += 1;
                    i += 1;
                }
                b']' => {
                    bracket = bracket.saturating_sub(1);
                    i += 1;
                }
                b',' if paren == 0 && bracket == 0 => {
                    out.push(&inner[start..i]);
                    i += 1;
                    start = i;
                }
                _ => {
                    i += 1;
                }
            }
        }
        out.push(&inner[start..]);
        out
    }

    fn parse_forgiving_selector_list(&mut self, inner: &'a str) -> Vec<ComplexSelector> {
        let mut out = Vec::new();
        for piece in Self::split_top_level_commas(inner) {
            let mut sub = Parser::new(piece);
            sub.next_id = self.next_id;
            sub.depth = self.depth;
            sub.in_has = self.in_has;
            sub.skip_ws_and_comments();
            if sub.eof() {
                continue;
            }
            if let Ok(sel) = sub.parse_complex_selector(false) {
                sub.skip_ws_and_comments();
                if sub.eof() {
                    self.next_id = sub.next_id;
                    out.push(sel);
                }
            }
        }
        out
    }

    fn parse_complex_selector(&mut self, allow_pseudo_el: bool) -> Result<ComplexSelector> {
        let mut parts = Vec::new();
        let mut combinators = Vec::new();
        let mut pseudo: Option<Pseudo> = None;

        let (first, first_pseudo) = self.parse_compound_selector(allow_pseudo_el)?;
        parts.push(first);
        if let Some(p) = first_pseudo {
            pseudo = Some(p);
        }

        loop {
            let saw_ws = self.skip_ws_and_comments();
            if self.eof() || matches!(self.peek(), Some(b',') | Some(b')')) {
                break;
            }
            // If we already parsed a pseudo-element, nothing further may follow in this complex selector.
            if pseudo.is_some() {
                return Err(parse_err("unexpected token after pseudo-element"));
            }
            let comb = match self.peek() {
                Some(b'>') => {
                    self.pos += 1;
                    self.skip_ws_and_comments();
                    Combinator::Child
                }
                Some(b'+') => {
                    self.pos += 1;
                    self.skip_ws_and_comments();
                    Combinator::NextSibling
                }
                Some(b'~') => {
                    self.pos += 1;
                    self.skip_ws_and_comments();
                    Combinator::SubsequentSibling
                }
                _ => {
                    if saw_ws {
                        Combinator::Descendant
                    } else {
                        return Err(parse_err("expected combinator or end of selector"));
                    }
                }
            };
            let (next_comp, next_pseudo) = self.parse_compound_selector(allow_pseudo_el)?;
            combinators.push(comb);
            parts.push(next_comp);
            if let Some(p) = next_pseudo {
                pseudo = Some(p);
            }
        }

        let id = self.alloc_id();
        Ok(ComplexSelector { id, parts, combinators, pseudo })
    }

    fn parse_compound_selector(
        &mut self,
        allow_pseudo_el: bool,
    ) -> Result<(CompoundSelector, Option<Pseudo>)> {
        let mut simples = Vec::new();
        let mut pseudo: Option<Pseudo> = None;

        self.skip_comments();

        // Optional leading type or universal selector (with optional namespace prefix).
        if let Some(type_sel) = self.try_parse_type_or_universal()? {
            simples.push(type_sel);
        }

        loop {
            self.skip_comments();
            match self.peek() {
                Some(b'#') => {
                    if pseudo.is_some() {
                        return Err(parse_err("id selector after pseudo-element"));
                    }
                    self.pos += 1;
                    let id = self.consume_ident()?;
                    simples.push(SimpleSelector::Id(id));
                }
                Some(b'.') => {
                    if pseudo.is_some() {
                        return Err(parse_err("class selector after pseudo-element"));
                    }
                    self.pos += 1;
                    let cls = self.consume_ident()?;
                    simples.push(SimpleSelector::Class(cls));
                }
                Some(b'[') => {
                    if pseudo.is_some() {
                        return Err(parse_err("attribute selector after pseudo-element"));
                    }
                    let attr = self.parse_attr_selector()?;
                    simples.push(SimpleSelector::Attr(attr));
                }
                Some(b':') => {
                    if pseudo.is_some() {
                        return Err(parse_err("selector after pseudo-element"));
                    }
                    self.pos += 1;
                    if self.peek() == Some(b':') {
                        self.pos += 1;
                        if !allow_pseudo_el {
                            return Err(parse_err("pseudo-element not allowed here"));
                        }
                        let name = self.consume_ident()?;
                        let p = parse_pseudo_element(&name, true)?;
                        pseudo = Some(p);
                    } else {
                        let name = self.consume_ident()?;
                        if self.peek() == Some(b'(') {
                            let pc = self.parse_functional_pseudo(&name)?;
                            simples.push(SimpleSelector::PseudoClass(pc));
                        } else if let Some(p) = try_legacy_pseudo_element(&name) {
                            if !allow_pseudo_el {
                                return Err(parse_err("pseudo-element not allowed here"));
                            }
                            pseudo = Some(p);
                        } else {
                            let pc = parse_non_functional_pseudo(&name)?;
                            simples.push(SimpleSelector::PseudoClass(pc));
                        }
                    }
                }
                _ => break,
            }
        }

        if simples.is_empty() && pseudo.is_none() {
            return Err(parse_err("empty compound selector"));
        }
        Ok((CompoundSelector { simples }, pseudo))
    }

    fn try_parse_type_or_universal(&mut self) -> Result<Option<SimpleSelector>> {
        let save = self.pos;
        match self.peek() {
            Some(b'|') => {
                // `|tag` or `|*` (but NOT `||` column combinator)
                if self.peek_at(1) == Some(b'|') {
                    return Err(parse_err("unsupported column combinator"));
                }
                self.pos += 1;
                if self.peek() == Some(b'*') {
                    self.pos += 1;
                    Ok(Some(SimpleSelector::Universal(NsMatch::None)))
                } else if self.starts_ident_at(self.pos) {
                    let tag = self.consume_ident()?;
                    Ok(Some(SimpleSelector::Type(NsMatch::None, tag)))
                } else {
                    Err(parse_err("expected tag or '*' after '|'"))
                }
            }
            Some(b'*') => {
                self.pos += 1;
                if self.peek() == Some(b'|') && self.peek_at(1) != Some(b'|') {
                    self.pos += 1;
                    if self.peek() == Some(b'*') {
                        self.pos += 1;
                        Ok(Some(SimpleSelector::Universal(NsMatch::Any)))
                    } else if self.starts_ident_at(self.pos) {
                        let tag = self.consume_ident()?;
                        Ok(Some(SimpleSelector::Type(NsMatch::Any, tag)))
                    } else {
                        Err(parse_err("expected tag or '*' after '*|'"))
                    }
                } else {
                    Ok(Some(SimpleSelector::Universal(NsMatch::Any)))
                }
            }
            Some(_) if self.starts_ident_at(self.pos) => {
                let ident = self.consume_ident()?;
                if self.peek() == Some(b'|') && self.peek_at(1) != Some(b'|') {
                    self.pos = save;
                    return Err(parse_err("undeclared namespace prefix"));
                }
                Ok(Some(SimpleSelector::Type(NsMatch::Any, ident)))
            }
            _ => Ok(None),
        }
    }

    fn parse_attr_selector(&mut self) -> Result<AttrSelector> {
        self.pos += 1; // '['
        self.skip_ws_and_comments();

        let ns = if self.peek() == Some(b'|') {
            self.pos += 1;
            NsMatch::None
        } else if self.peek() == Some(b'*') && self.peek_at(1) == Some(b'|') {
            self.pos += 2;
            NsMatch::Any
        } else {
            NsMatch::None
        };

        let name = self.consume_ident()?;
        if self.peek() == Some(b'|') && self.peek_at(1) != Some(b'=') {
            return Err(parse_err("undeclared attribute namespace prefix"));
        }

        self.skip_ws_and_comments();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(AttrSelector {
                ns,
                name,
                op: AttrOp::Exists,
                value: String::new(),
                case: CaseFlag::Default,
            });
        }

        let op = match (self.peek(), self.peek_at(1)) {
            (Some(b'='), _) => {
                self.pos += 1;
                AttrOp::Equals
            }
            (Some(b'~'), Some(b'=')) => {
                self.pos += 2;
                AttrOp::Includes
            }
            (Some(b'|'), Some(b'=')) => {
                self.pos += 2;
                AttrOp::DashMatch
            }
            (Some(b'^'), Some(b'=')) => {
                self.pos += 2;
                AttrOp::Prefix
            }
            (Some(b'$'), Some(b'=')) => {
                self.pos += 2;
                AttrOp::Suffix
            }
            (Some(b'*'), Some(b'=')) => {
                self.pos += 2;
                AttrOp::Substring
            }
            _ => return Err(parse_err("expected attribute operator or ']'")),
        };

        self.skip_ws_and_comments();
        let value = match self.peek() {
            Some(b'"') | Some(b'\'') => self.consume_string()?,
            Some(_) if self.starts_ident_at(self.pos) => self.consume_ident()?,
            _ => return Err(parse_err("expected attribute value")),
        };

        self.skip_ws_and_comments();
        let mut case = CaseFlag::Default;
        if self.peek() != Some(b']') {
            let flag = self.consume_ident()?;
            if flag.eq_ignore_ascii_case("i") {
                case = CaseFlag::Insensitive;
            } else if flag.eq_ignore_ascii_case("s") {
                case = CaseFlag::Sensitive;
            } else {
                return Err(parse_err(format!("invalid attribute flag '{flag}'")));
            }
            self.skip_ws_and_comments();
        }

        if self.peek() != Some(b']') {
            return Err(parse_err("expected ']'"));
        }
        self.pos += 1;

        Ok(AttrSelector { ns, name, op, value, case })
    }

    fn parse_functional_pseudo(&mut self, name: &str) -> Result<PseudoClass> {
        if self.depth >= MAX_NESTING {
            return Err(parse_err("selector nesting too deep"));
        }
        self.depth += 1;
        self.pos += 1; // '('
        let res = self.parse_functional_pseudo_inner(name);
        self.depth -= 1;
        res
    }

    fn parse_functional_pseudo_inner(&mut self, name: &str) -> Result<PseudoClass> {
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "is" | "where" => {
                let inner = self.consume_balanced_paren_inner()?;
                let list = self.parse_forgiving_selector_list(inner);
                if lower == "is" {
                    Ok(PseudoClass::Is(list))
                } else {
                    Ok(PseudoClass::Where(list))
                }
            }
            "not" => {
                let list = self.parse_selector_list(false)?;
                self.skip_ws_and_comments();
                if self.peek() != Some(b')') {
                    return Err(parse_err("expected ')' after :not(...)"));
                }
                self.pos += 1;
                Ok(PseudoClass::Not(list))
            }
            "has" => {
                if self.in_has {
                    return Err(parse_err("nested :has() is not allowed"));
                }
                let prev_has = self.in_has;
                self.in_has = true;
                let res = self.parse_relative_selector_list();
                self.in_has = prev_has;
                let items = res?;
                self.skip_ws_and_comments();
                if self.peek() != Some(b')') {
                    return Err(parse_err("expected ')' after :has(...)"));
                }
                self.pos += 1;
                let id = self.alloc_id();
                Ok(PseudoClass::Has { id, items })
            }
            "nth-child" | "nth-last-child" => {
                let (anb, of_sel) = self.parse_nth_args(true)?;
                if lower == "nth-child" {
                    Ok(PseudoClass::NthChild(anb, of_sel))
                } else {
                    Ok(PseudoClass::NthLastChild(anb, of_sel))
                }
            }
            "nth-of-type" | "nth-last-of-type" => {
                let (anb, _) = self.parse_nth_args(false)?;
                if lower == "nth-of-type" {
                    Ok(PseudoClass::NthOfType(anb))
                } else {
                    Ok(PseudoClass::NthLastOfType(anb))
                }
            }
            "heading" => {
                let inner = self.consume_balanced_paren_inner()?;
                let mut mask=0u8;
                for item in inner.split(',') {
                    let n=item.trim().parse::<i32>().map_err(|_| parse_err("expected heading level"))?;
                    if (1..=6).contains(&n) { mask |= 1u8 << n; }
                }
                Ok(PseudoClass::Heading(mask))
            }
            "lang" => {
                let mut ranges = Vec::new();
                loop {
                    self.skip_ws_and_comments();
                    let range = match self.peek() {
                        Some(b'"') | Some(b'\'') => self.consume_string()?,
                        Some(_) if self.starts_ident_at(self.pos) => self.consume_ident()?,
                        _ => return Err(parse_err("expected language range in :lang()")),
                    };
                    if range.is_empty() {
                        return Err(parse_err("empty language range in :lang()"));
                    }
                    ranges.push(range);
                    self.skip_ws_and_comments();
                    if self.peek() == Some(b',') {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                if self.peek() != Some(b')') {
                    return Err(parse_err("expected ')' after :lang(...)"));
                }
                self.pos += 1;
                Ok(PseudoClass::Lang(ranges))
            }
            "dir" => {
                self.skip_ws_and_comments();
                let dir = self.consume_ident()?;
                self.skip_ws_and_comments();
                if self.peek() != Some(b')') {
                    return Err(parse_err("expected ')' after :dir(...)"));
                }
                self.pos += 1;
                Ok(PseudoClass::Dir(dir.to_ascii_lowercase()))
            }
            "host" => {
                self.skip_ws_and_comments();
                let (comp, _) = self.parse_compound_selector(false)?;
                self.skip_ws_and_comments();
                if self.peek() != Some(b')') {
                    return Err(parse_err("expected ')' after :host(...)"));
                }
                self.pos += 1;
                Ok(PseudoClass::Host(Some(Box::new(comp))))
            }
            _ => Err(parse_err(format!("unknown functional pseudo-class ':{name}()'"))),
        }
    }

    fn parse_nth_args(&mut self, allow_of: bool) -> Result<(AnPlusB, Option<Vec<ComplexSelector>>)> {
        let anb = self.parse_an_plus_b()?;
        self.skip_ws_and_comments();
        let of_sel = if self.peek() == Some(b')') {
            None
        } else if allow_of && self.try_consume_of_keyword() {
            let list = self.parse_selector_list(false)?;
            self.skip_ws_and_comments();
            Some(list)
        } else {
            return Err(parse_err("unexpected token in :nth-*()"));
        };
        if self.peek() != Some(b')') {
            return Err(parse_err("expected ')' in :nth-*()"));
        }
        self.pos += 1;
        Ok((anb, of_sel))
    }

    fn try_consume_of_keyword(&mut self) -> bool {
        let save = self.pos;
        if self.starts_ident_at(self.pos) {
            if let Ok(ident) = self.consume_ident() {
                if ident.eq_ignore_ascii_case("of") {
                    return true;
                }
            }
        }
        self.pos = save;
        false
    }

    fn parse_an_plus_b(&mut self) -> Result<AnPlusB> {
        self.skip_ws_and_comments();

        // Check `odd` / `even` keywords.
        if self.starts_ident_at(self.pos) {
            let save = self.pos;
            let ident = self.consume_ident()?;
            if ident.eq_ignore_ascii_case("odd") {
                return Ok(AnPlusB { a: 2, b: 1 });
            }
            if ident.eq_ignore_ascii_case("even") {
                return Ok(AnPlusB { a: 2, b: 0 });
            }
            // Could be `n`, `n-1`, `-n`, `-n-1`, etc. Rewind and parse An+B cleanly.
            self.pos = save;
        }

        let sign: i64 = match self.peek() {
            Some(b'+') => {
                self.pos += 1;
                1
            }
            Some(b'-') => {
                self.pos += 1;
                -1
            }
            _ => 1,
        };

        // No whitespace allowed between leading sign and digits or 'n'.
        let a: i64;
        match self.peek() {
            Some(b) if b.is_ascii_digit() => {
                let num = self.consume_u64_saturated();
                if self.peek() == Some(b'.') {
                    return Err(parse_err("float not allowed in An+B"));
                }
                let signed = signed_i64(sign, num);
                if matches!(self.peek(), Some(b'n') | Some(b'N')) {
                    self.pos += 1;
                    a = signed;
                } else {
                    // Pure integer B: must not be followed immediately by ident chars (e.g. `2px`).
                    if matches!(self.peek(), Some(c) if is_ident_byte(c) || c == b'\\') {
                        return Err(parse_err("invalid unit in An+B"));
                    }
                    return Ok(AnPlusB { a: 0, b: signed });
                }
            }
            Some(b'n') | Some(b'N') => {
                self.pos += 1;
                a = sign;
            }
            _ => return Err(parse_err("invalid An+B expression")),
        }

        // After 'n'/'N': immediately next char must NOT be an ident char other than '-' (e.g. `2nx`, `n2`).
        if let Some(c) = self.peek() {
            if c != b'-' && (is_ident_byte(c) || c == b'\\') {
                return Err(parse_err("invalid characters after 'n' in An+B"));
            }
        }

        // Optional B part: [ws]? ('+' | '-') [ws]? digits
        let save_after_n = self.pos;
        self.skip_ws_and_comments();
        let b_sign: i64 = match self.peek() {
            Some(b'+') => {
                self.pos += 1;
                1
            }
            Some(b'-') => {
                self.pos += 1;
                -1
            }
            _ => {
                self.pos = save_after_n;
                return Ok(AnPlusB { a, b: 0 });
            }
        };

        // Note: CSS Syntax 3 forbids double signs (`2n + -1` or `2n ++ 1`).
        self.skip_ws_and_comments();
        if !matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            return Err(parse_err("expected integer after sign in An+B"));
        }
        let b_num = self.consume_u64_saturated();
        if self.peek() == Some(b'.') || matches!(self.peek(), Some(c) if is_ident_byte(c) || c == b'\\') {
            return Err(parse_err("invalid offset in An+B"));
        }
        Ok(AnPlusB { a, b: signed_i64(b_sign, b_num) })
    }

    fn consume_u64_saturated(&mut self) -> u64 {
        let mut val: u64 = 0;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                val = val.saturating_mul(10).saturating_add((b - b'0') as u64);
                self.pos += 1;
            } else {
                break;
            }
        }
        val
    }
}

fn signed_i64(sign: i64, mag: u64) -> i64 {
    if sign < 0 {
        if mag > i64::MAX as u64 {
            i64::MIN
        } else {
            -(mag as i64)
        }
    } else if mag > i64::MAX as u64 {
        i64::MAX
    } else {
        mag as i64
    }
}

fn try_legacy_pseudo_element(name: &str) -> Option<Pseudo> {
    if name.eq_ignore_ascii_case("before") {
        Some(Pseudo::Before)
    } else if name.eq_ignore_ascii_case("after") {
        Some(Pseudo::After)
    } else {
        None
    }
}

fn parse_pseudo_element(name: &str, double_colon: bool) -> Result<Pseudo> {
    if name.eq_ignore_ascii_case("before") {
        Ok(Pseudo::Before)
    } else if name.eq_ignore_ascii_case("after") {
        Ok(Pseudo::After)
    } else if double_colon && name.eq_ignore_ascii_case("marker") {
        Ok(Pseudo::Marker)
    } else if double_colon && name.eq_ignore_ascii_case("placeholder") {
        Ok(Pseudo::Placeholder)
    } else {
        Err(parse_err(format!("unknown pseudo-element '::{name}'")))
    }
}

fn parse_non_functional_pseudo(name: &str) -> Result<PseudoClass> {
    match name.to_ascii_lowercase().as_str() {
        "root" => Ok(PseudoClass::Root),
        "empty" => Ok(PseudoClass::Empty),
        "first-child" => Ok(PseudoClass::FirstChild),
        "last-child" => Ok(PseudoClass::LastChild),
        "only-child" => Ok(PseudoClass::OnlyChild),
        "first-of-type" => Ok(PseudoClass::FirstOfType),
        "last-of-type" => Ok(PseudoClass::LastOfType),
        "only-of-type" => Ok(PseudoClass::OnlyOfType),
        "checked" => Ok(PseudoClass::Checked),
        "disabled" => Ok(PseudoClass::Disabled),
        "enabled" => Ok(PseudoClass::Enabled),
        "required" => Ok(PseudoClass::Required),
        "optional" => Ok(PseudoClass::Optional),
        "read-only" => Ok(PseudoClass::ReadOnly),
        "read-write" => Ok(PseudoClass::ReadWrite),
        "placeholder-shown" => Ok(PseudoClass::PlaceholderShown),
        "link" => Ok(PseudoClass::Link),
        "any-link" => Ok(PseudoClass::AnyLink),
        "visited" => Ok(PseudoClass::Visited),
        "hover" => Ok(PseudoClass::Hover),
        "focus" => Ok(PseudoClass::Focus),
        "focus-visible" => Ok(PseudoClass::FocusVisible),
        "focus-within" => Ok(PseudoClass::FocusWithin),
        "active" => Ok(PseudoClass::Active),
        "target" => Ok(PseudoClass::Target),
        "heading" => Ok(PseudoClass::Heading(0b0111_1110)),
        "open" => Ok(PseudoClass::Open),
        "defined" => Ok(PseudoClass::Defined),
        "scope" => Ok(PseudoClass::Scope),
        "host" => Ok(PseudoClass::Host(None)),
        _ => Err(parse_err(format!("unknown pseudo-class ':{name}'"))),
    }
}

fn specificity_of_list(list: &[ComplexSelector]) -> Specificity {
    list.iter().fold(Specificity::ZERO, |acc, s| acc.max(specificity_of_complex(s)))
}

fn specificity_of_compound(comp: &CompoundSelector) -> Specificity {
    let mut spec = Specificity::ZERO;
    for s in &comp.simples {
        let add = match s {
            SimpleSelector::Universal(_) => Specificity::ZERO,
            SimpleSelector::Type(_, _) => Specificity::TAG,
            SimpleSelector::Id(_) => Specificity::ID,
            SimpleSelector::Class(_) | SimpleSelector::Attr(_) => Specificity::CLASS,
            SimpleSelector::PseudoClass(pc) => match pc {
                PseudoClass::Where(_) => Specificity::ZERO,
                PseudoClass::Is(l) | PseudoClass::Not(l) => specificity_of_list(l),
                PseudoClass::Has { items, .. } => items
                    .iter()
                    .fold(Specificity::ZERO, |acc, r| acc.max(specificity_of_complex(&r.selector))),
                PseudoClass::NthChild(_, Some(of)) | PseudoClass::NthLastChild(_, Some(of)) => {
                    Specificity::CLASS.add(specificity_of_list(of))
                }
                PseudoClass::Host(Some(inner)) => {
                    Specificity::CLASS.add(specificity_of_compound(inner))
                }
                _ => Specificity::CLASS,
            },
        };
        spec = spec.add(add);
    }
    spec
}

pub(crate) fn specificity_of_complex(sel: &ComplexSelector) -> Specificity {
    let mut spec = Specificity::ZERO;
    for part in &sel.parts {
        spec = spec.add(specificity_of_compound(part));
    }
    if sel.pseudo.is_some() {
        spec = spec.add(Specificity::TAG);
    }
    spec
}

fn extract_key(sel: &ComplexSelector) -> Key {
    let Some(last) = sel.parts.last() else {
        return Key::Any;
    };
    let mut class_key: Option<&str> = None;
    let mut tag_key: Option<&str> = None;
    let mut root = false;
    let mut attr_key: Option<&str> = None;
    for simple in &last.simples {
        match simple {
            SimpleSelector::Id(id) => return Key::Id(id.clone()),
            SimpleSelector::Class(c) if class_key.is_none() => class_key = Some(c),
            SimpleSelector::Type(_, t) if tag_key.is_none() => tag_key = Some(t),
            SimpleSelector::PseudoClass(PseudoClass::Root) => root = true,
            SimpleSelector::Attr(a) if attr_key.is_none() => attr_key = Some(&a.name),
            _ => {}
        }
    }
    if let Some(c) = class_key {
        Key::Class(c.to_string())
    } else if let Some(t) = tag_key {
        Key::Tag(t.to_ascii_lowercase())
    } else if root {
        Key::Root
    } else if let Some(a) = attr_key {
        Key::Attr(a.to_ascii_lowercase())
    } else {
        Key::Any
    }
}

pub(crate) fn parse_selector_list(input: &str) -> Result<SelectorList> {
    let mut parser = Parser::new(input);
    parser.skip_ws_and_comments();
    if parser.eof() {
        return Err(parse_err("empty selector"));
    }
    let raw = parser.parse_selector_list(true)?;
    parser.skip_ws_and_comments();
    if !parser.eof() {
        return Err(parse_err("trailing characters after selector"));
    }
    let items = raw
        .into_iter()
        .map(|complex| {
            let specificity = specificity_of_complex(&complex).pack();
            let pseudo = complex.pseudo;
            let key = extract_key(&complex);
            let anc = super::matcher::ancestor_hashes(&complex);
            Selector { specificity, pseudo, key, complex, anc }
        })
        .collect();
    Ok(SelectorList { items })
}
