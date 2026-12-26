use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use url::Url;

const ROBOTS_TTL: Duration = Duration::from_secs(3600);
const MAX_CACHED_ORIGINS: usize = 512;

#[derive(Debug, Clone)]
enum RuleKind {
    Allow,
    Disallow,
}

#[derive(Debug, Clone)]
struct RobotsRule {
    kind: RuleKind,
    pattern: String,
}

#[derive(Debug, Clone)]
pub(crate) struct RobotsGroup {
    agents: Vec<String>,
    rules: Vec<RobotsRule>,
}

#[derive(Debug, Clone)]
pub(crate) enum RobotsPolicy {
    AllowAll,
    DisallowAll,
    Rules(Vec<RobotsGroup>),
}

impl RobotsPolicy {
    pub fn parse(body: &str) -> Self {
        let text = body.strip_prefix('\u{feff}').unwrap_or(body);
        let mut groups: Vec<RobotsGroup> = Vec::new();
        let mut current_agents: Vec<String> = Vec::new();
        let mut current_rules: Vec<RobotsRule> = Vec::new();
        let mut seen_rule_in_group = false;

        for raw_line in text.lines() {
            let line = match raw_line.split_once('#') {
                Some((before, _)) => before.trim(),
                None => raw_line.trim(),
            };
            if line.is_empty() {
                continue;
            }
            let Some((field, val)) = line.split_once(':') else {
                continue;
            };
            let field = field.trim();
            let val = val.trim();

            if field.eq_ignore_ascii_case("user-agent") {
                if seen_rule_in_group && !current_agents.is_empty() {
                    groups.push(RobotsGroup {
                        agents: std::mem::take(&mut current_agents),
                        rules: std::mem::take(&mut current_rules),
                    });
                    seen_rule_in_group = false;
                }
                if !val.is_empty() {
                    current_agents.push(val.to_ascii_lowercase());
                }
            } else if field.eq_ignore_ascii_case("disallow") {
                if !current_agents.is_empty() {
                    seen_rule_in_group = true;
                    if !val.is_empty() {
                        current_rules.push(RobotsRule {
                            kind: RuleKind::Disallow,
                            pattern: val.to_string(),
                        });
                    }
                }
            } else if field.eq_ignore_ascii_case("allow") && !current_agents.is_empty() {
                seen_rule_in_group = true;
                if !val.is_empty() {
                    current_rules.push(RobotsRule {
                        kind: RuleKind::Allow,
                        pattern: val.to_string(),
                    });
                }
            }
        }

        if !current_agents.is_empty() {
            groups.push(RobotsGroup {
                agents: current_agents,
                rules: current_rules,
            });
        }

        RobotsPolicy::Rules(groups)
    }

    pub fn is_allowed(&self, user_agent: &str, path_and_query: &str) -> bool {
        match self {
            RobotsPolicy::AllowAll => true,
            RobotsPolicy::DisallowAll => false,
            RobotsPolicy::Rules(groups) => {
                let tokens = extract_product_tokens(user_agent);
                let mut best_specific_len = 0usize;
                let mut matched_specific: Vec<&RobotsRule> = Vec::new();
                let mut matched_wildcard: Vec<&RobotsRule> = Vec::new();

                for group in groups {
                    let mut group_best = 0usize;
                    let mut has_wildcard = false;
                    for agent in &group.agents {
                        if agent == "*" {
                            has_wildcard = true;
                            continue;
                        }
                        if tokens
                            .iter()
                            .any(|t| t == agent || t.starts_with(agent.as_str()))
                        {
                            group_best = group_best.max(agent.len());
                        }
                    }
                    if group_best > 0 {
                        if group_best > best_specific_len {
                            best_specific_len = group_best;
                            matched_specific.clear();
                            matched_specific.extend(group.rules.iter());
                        } else if group_best == best_specific_len {
                            matched_specific.extend(group.rules.iter());
                        }
                    } else if has_wildcard {
                        matched_wildcard.extend(group.rules.iter());
                    }
                }

                let active = if best_specific_len > 0 {
                    &matched_specific
                } else {
                    &matched_wildcard
                };

                let mut best_len = 0usize;
                let mut allowed = true;
                for rule in active {
                    if robots_pattern_matches(&rule.pattern, path_and_query) {
                        let plen = rule.pattern.len();
                        if plen > best_len {
                            best_len = plen;
                            allowed = matches!(rule.kind, RuleKind::Allow);
                        } else if plen == best_len && matches!(rule.kind, RuleKind::Allow) {
                            // RFC 9309: Allow wins ties of equal pattern length.
                            allowed = true;
                        }
                    }
                }
                allowed
            }
        }
    }
}

fn extract_product_tokens(user_agent: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = user_agent.to_ascii_lowercase();
    for segment in lower.split(|c: char| {
        c.is_ascii_whitespace() || matches!(c, '(' | ')' | ';' | ',')
    }) {
        let token = segment.split('/').next().unwrap_or("").trim();
        if !token.is_empty()
            && token != "mozilla"
            && token != "compatible"
            && token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            out.push(token.to_string());
        }
    }
    if out.is_empty() && !lower.trim().is_empty() {
        out.push(lower.trim().to_string());
    }
    out
}

/// RFC 9309 wildcard (`*`) and end-anchor (`$`) matcher without regex backtracking blowup.
fn robots_pattern_matches(pattern: &str, target: &str) -> bool {
    let (pat, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let p = pat.as_bytes();
    let t = target.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while pi < p.len() {
        if p[pi] == b'*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if ti < t.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some(sp) = star_pi {
            if star_ti < t.len() {
                star_ti += 1;
                ti = star_ti;
                pi = sp + 1;
            } else {
                return false;
            }
        } else {
            return false;
        }
    }

    if anchored {
        if ti == t.len() {
            return true;
        }
        // If there was a wildcard earlier, try advancing it to match the anchored suffix at the end.
        if let Some(sp) = star_pi {
            let tail = &p[sp + 1..];
            if !tail.contains(&b'*') {
                return t.len() >= star_ti && t[star_ti..].ends_with(tail);
            }
        }
        false
    } else {
        true
    }
}

pub fn origin_key(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    let port = url.port_or_known_default()?;
    Some(format!("{}://{}:{}", url.scheme(), host.to_ascii_lowercase(), port))
}

pub fn robots_url_for(url: &Url) -> Option<Url> {
    let mut r = url.clone();
    r.set_path("/robots.txt");
    r.set_query(None);
    r.set_fragment(None);
    Some(r)
}

pub fn path_and_query(url: &Url) -> String {
    match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    }
}

struct CachedRobots {
    policy: RobotsPolicy,
    expires_at: Instant,
}

pub struct RobotsCache {
    entries: Mutex<HashMap<String, CachedRobots>>,
}

impl Default for RobotsCache {
    fn default() -> Self {
        Self::new()
    }
}

impl RobotsCache {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub fn get(&self, origin: &str) -> Option<RobotsPolicy> {
        let now = Instant::now();
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get(origin) {
            if now < entry.expires_at {
                return Some(entry.policy.clone());
            }
            guard.remove(origin);
        }
        None
    }

    pub fn insert(&self, origin: String, policy: RobotsPolicy) {
        let now = Instant::now();
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_CACHED_ORIGINS {
            guard.retain(|_, v| now < v.expires_at);
            if guard.len() >= MAX_CACHED_ORIGINS {
                if let Some(oldest) = guard
                    .iter()
                    .min_by_key(|(_, v)| v.expires_at)
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest);
                }
            }
        }
        guard.insert(
            origin,
            CachedRobots {
                policy,
                expires_at: now + ROBOTS_TTL,
            },
        );
    }
}
