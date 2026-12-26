//! Structural main-content finder (site-agnostic).
use crate::util::{attr_ci, find_body, is_non_content_tag, sanitize_unicode, MAX_DEPTH};
use crate::visibility::VisState;
use anvil_dom::{Document, NodeData};
use anvil_types::{NodeId, StyleMap};

pub(crate) struct MainScope {
    pub root: NodeId,
    pub skip_boilerplate: bool,
    pub inside_main_or_article: bool,
}

pub(crate) fn is_boilerplate_element(doc: &Document, id: NodeId, inside_main_or_article: bool) -> bool {
    let tag = doc.tag(id);
    if matches!(tag, "nav" | "aside") {
        return true;
    }
    if !inside_main_or_article && matches!(tag, "header" | "footer") {
        return true;
    }
    if let Some(role) = attr_ci(doc, id, "role") {
        let r = role.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        if matches!(
            r.as_str(),
            "navigation" | "banner" | "contentinfo" | "complementary" | "search" | "menubar"
        ) {
            return true;
        }
    }
    false
}

pub(crate) fn find_main_scope(
    doc: &Document,
    styles: &StyleMap,
    visible_only: bool,
) -> MainScope {
    let body = find_body(doc);

    // 1. Prefer explicit `<main>` or `role="main"` with real content.
    let mut main_candidates = Vec::new();
    let mut article_candidates = Vec::new();
    let mut block_candidates = Vec::new();

    collect_candidates(
        doc,
        styles,
        visible_only,
        body,
        VisState::default(),
        0,
        false,
        &mut main_candidates,
        &mut article_candidates,
        &mut block_candidates,
    );

    if let Some((id, _)) = main_candidates
        .into_iter()
        .filter(|(_, m)| m.total_chars > 0)
        .max_by(|a, b| a.1.score().total_cmp(&b.1.score()))
    {
        return MainScope {
            root: id,
            skip_boilerplate: true,
            inside_main_or_article: true,
        };
    }

    // 2. Prefer strongest `<article>` if it holds a substantial share of the page prose.
    let body_metrics = measure_metrics(doc, styles, visible_only, body, VisState::default(), 0, false);
    if let Some((art_id, art_m)) = article_candidates
        .into_iter()
        .filter(|(_, m)| m.total_chars > 0)
        .max_by(|a, b| a.1.score().total_cmp(&b.1.score()))
    {
        if body_metrics.total_chars == 0
            || art_m.total_chars * 10 >= body_metrics.total_chars * 3
            || art_m.score() >= body_metrics.score() * 0.5
        {
            return MainScope {
                root: art_id,
                skip_boilerplate: true,
                inside_main_or_article: true,
            };
        }
    }

    // 3. Score structural block containers (div/section/td) against body.
    if let Some((best_id, best_m)) = block_candidates
        .into_iter()
        .filter(|(id, m)| *id != body && m.total_chars >= 40)
        .max_by(|a, b| a.1.score().total_cmp(&b.1.score()))
    {
        if best_m.score() > body_metrics.score() * 0.85 {
            let tag = doc.tag(best_id);
            return MainScope {
                root: best_id,
                skip_boilerplate: true,
                inside_main_or_article: matches!(tag, "main" | "article"),
            };
        }
    }

    MainScope {
        root: body,
        skip_boilerplate: true,
        inside_main_or_article: false,
    }
}

#[derive(Default, Clone, Copy)]
struct Metrics {
    total_chars: usize,
    link_chars: usize,
    prose_chars: usize,
    paragraphs: usize,
    headings: usize,
    punctuation: usize,
}

impl Metrics {
    fn score(&self) -> f64 {
        if self.total_chars == 0 {
            return 0.0;
        }
        let link_density = self.link_chars as f64 / self.total_chars as f64;
        let base = self.prose_chars as f64
            + self.total_chars as f64 * 0.25
            + self.paragraphs as f64 * 25.0
            + self.headings as f64 * 15.0
            + self.punctuation as f64 * 4.0;
        base * (1.0 - link_density).max(0.05)
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_candidates(
    doc: &Document,
    styles: &StyleMap,
    visible_only: bool,
    id: NodeId,
    vis: VisState,
    depth: usize,
    in_boilerplate: bool,
    mains: &mut Vec<(NodeId, Metrics)>,
    articles: &mut Vec<(NodeId, Metrics)>,
    blocks: &mut Vec<(NodeId, Metrics)>,
) {
    if depth > MAX_DEPTH {
        return;
    }
    let Some(node) = doc.get(id) else {
        return;
    };
    let (next_vis, next_bp) = match &node.data {
        NodeData::Element(e) => {
            if is_non_content_tag(&e.tag) {
                return;
            }
            let v = if visible_only { vis.child_for(doc, id, styles) } else { vis };
            if visible_only && v.hard_hidden {
                return;
            }
            let is_main = e.tag == "main"
                || attr_ci(doc, id, "role")
                    .is_some_and(|r| r.split_whitespace().any(|t| t.eq_ignore_ascii_case("main")));
            let is_article = e.tag == "article"
                || attr_ci(doc, id, "role")
                    .is_some_and(|r| r.split_whitespace().any(|t| t.eq_ignore_ascii_case("article")));
            let bp = in_boilerplate || (!is_main && !is_article && is_boilerplate_element(doc, id, false));

            if is_main && !in_boilerplate {
                let m = measure_metrics(doc, styles, visible_only, id, v, depth, true);
                mains.push((id, m));
            } else if is_article && !in_boilerplate {
                let m = measure_metrics(doc, styles, visible_only, id, v, depth, true);
                articles.push((id, m));
            } else if !bp && matches!(e.tag.as_str(), "section" | "div" | "td") {
                let m = measure_metrics(doc, styles, visible_only, id, v, depth, false);
                blocks.push((id, m));
            }
            (v, bp)
        }
        _ => (vis, in_boilerplate),
    };

    for &child in &node.children {
        collect_candidates(
            doc,
            styles,
            visible_only,
            child,
            next_vis,
            depth + 1,
            next_bp,
            mains,
            articles,
            blocks,
        );
    }
}

fn measure_metrics(
    doc: &Document,
    styles: &StyleMap,
    visible_only: bool,
    root: NodeId,
    root_vis: VisState,
    base_depth: usize,
    inside_main_or_article: bool,
) -> Metrics {
    let mut m = Metrics::default();
    let mut stack = vec![(root, root_vis, base_depth, false, false, false)];
    while let Some((id, vis, depth, in_link, in_prose, is_child)) = stack.pop() {
        if depth > MAX_DEPTH {
            continue;
        }
        let Some(node) = doc.get(id) else {
            continue;
        };
        match &node.data {
            NodeData::Text(t) => {
                if visible_only && vis.is_text_hidden() {
                    continue;
                }
                let cleaned = if visible_only { sanitize_unicode(t) } else { t.clone() };
                let trimmed = cleaned.trim();
                let n = trimmed.chars().count();
                if n == 0 {
                    continue;
                }
                m.total_chars += n;
                if in_link {
                    m.link_chars += n;
                }
                if in_prose && !in_link {
                    m.prose_chars += n;
                }
                m.punctuation += trimmed
                    .chars()
                    .filter(|c| matches!(c, '.' | ',' | ';' | ':' | '?' | '!'))
                    .count();
            }
            NodeData::Element(e) => {
                if is_non_content_tag(&e.tag) {
                    continue;
                }
                let next_vis = if is_child && visible_only {
                    vis.child_for(doc, id, styles)
                } else {
                    vis
                };
                if visible_only && next_vis.hard_hidden {
                    continue;
                }
                if is_child && is_boilerplate_element(doc, id, inside_main_or_article) {
                    continue;
                }
                if e.tag == "p" {
                    m.paragraphs += 1;
                } else if matches!(e.tag.as_str(), "h1" | "h2" | "h3") {
                    m.headings += 1;
                }
                let next_link = in_link || e.tag == "a";
                let next_prose = in_prose
                    || matches!(e.tag.as_str(), "p" | "li" | "blockquote" | "pre" | "dd" | "dt");
                for &child in node.children.iter().rev() {
                    stack.push((child, next_vis, depth + 1, next_link, next_prose, true));
                }
            }
            NodeData::Document | NodeData::Fragment => {
                for &child in node.children.iter().rev() {
                    stack.push((child, vis, depth + 1, in_link, in_prose, true));
                }
            }
            NodeData::Doctype { .. } | NodeData::Comment(_) => {}
        }
    }
    m
}
