//! Visible text normalization and similarity scoring (handles Latin, RTL, CJK, and emoji).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MAX_TOKENS_FOR_LCS: usize = 1024;
const MAX_CHARS_FOR_BIGRAM: usize = 32_768;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextComparison {
    pub provided: bool,
    pub exact_match: bool,
    pub similarity_pct: f64,
    pub ref_chars: usize,
    pub sut_chars: usize,
    pub ref_words: usize,
    pub sut_words: usize,
    pub ref_preview: String,
    pub sut_preview: String,
}

pub fn normalize_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() || ch == '\u{00A0}' {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

fn preview(s: &str, max_chars: usize) -> String {
    let mut it = s.chars();
    let head: String = it.by_ref().take(max_chars).collect();
    if it.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
}

fn bigram_dice(a: &str, b: &str) -> f64 {
    let ca: Vec<char> = a.chars().take(MAX_CHARS_FOR_BIGRAM).collect();
    let cb: Vec<char> = b.chars().take(MAX_CHARS_FOR_BIGRAM).collect();
    if ca.is_empty() && cb.is_empty() {
        return 1.0;
    }
    if ca.is_empty() || cb.is_empty() {
        return 0.0;
    }
    if ca.len() == 1 || cb.len() == 1 {
        let mut set_a: HashMap<char, usize> = HashMap::new();
        for ch in &ca {
            *set_a.entry(*ch).or_insert(0) += 1;
        }
        let mut inter = 0usize;
        for ch in &cb {
            if let Some(c) = set_a.get_mut(ch) {
                if *c > 0 {
                    *c -= 1;
                    inter += 1;
                }
            }
        }
        return (2.0 * inter as f64) / (ca.len() + cb.len()) as f64;
    }
    let mut counts: HashMap<(char, char), usize> = HashMap::with_capacity(ca.len());
    for w in ca.windows(2) {
        *counts.entry((w[0], w[1])).or_insert(0) += 1;
    }
    let mut inter = 0usize;
    for w in cb.windows(2) {
        if let Some(c) = counts.get_mut(&(w[0], w[1])) {
            if *c > 0 {
                *c -= 1;
                inter += 1;
            }
        }
    }
    let total = (ca.len() - 1) + (cb.len() - 1);
    (2.0 * inter as f64) / total as f64
}

fn word_lcs_ratio(a: &[&str], b: &[&str]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let a = if a.len() > MAX_TOKENS_FOR_LCS {
        &a[..MAX_TOKENS_FOR_LCS]
    } else {
        a
    };
    let b = if b.len() > MAX_TOKENS_FOR_LCS {
        &b[..MAX_TOKENS_FOR_LCS]
    } else {
        b
    };
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let mut prev = vec![0u32; short.len() + 1];
    let mut curr = vec![0u32; short.len() + 1];
    for &lw in long {
        curr[0] = 0;
        for (j, &sw) in short.iter().enumerate() {
            curr[j + 1] = if lw == sw {
                prev[j] + 1
            } else {
                prev[j + 1].max(curr[j])
            };
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    (2.0 * prev[short.len()] as f64) / (a.len() + b.len()) as f64
}

pub fn compare_text(reference: &str, sut: Option<&str>) -> TextComparison {
    let nr = normalize_whitespace(reference);
    let rw: Vec<&str> = nr.split(' ').filter(|s| !s.is_empty()).collect();
    let Some(sut_raw) = sut else {
        return TextComparison {
            provided: false,
            exact_match: false,
            similarity_pct: 0.0,
            ref_chars: nr.chars().count(),
            sut_chars: 0,
            ref_words: rw.len(),
            sut_words: 0,
            ref_preview: preview(&nr, 240),
            sut_preview: String::new(),
        };
    };
    let ns = normalize_whitespace(sut_raw);
    let sw: Vec<&str> = ns.split(' ').filter(|s| !s.is_empty()).collect();
    let exact = nr == ns;
    let sim = if exact {
        1.0
    } else if rw.len() >= 3 && sw.len() >= 3 {
        // Hybrid handles both word-level reordering/edits and CJK strings lacking spaces.
        0.5 * word_lcs_ratio(&rw, &sw) + 0.5 * bigram_dice(&nr, &ns)
    } else {
        bigram_dice(&nr, &ns)
    };
    TextComparison {
        provided: true,
        exact_match: exact,
        similarity_pct: (sim * 10000.0).round() / 100.0,
        ref_chars: nr.chars().count(),
        sut_chars: ns.chars().count(),
        ref_words: rw.len(),
        sut_words: sw.len(),
        ref_preview: preview(&nr, 240),
        sut_preview: preview(&ns, 240),
    }
}
