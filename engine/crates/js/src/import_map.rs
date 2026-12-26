//! `<script type="importmap">`: names a page gives to module URLs.
use url::Url;

type Table = Vec<(String, Option<String>)>;
#[derive(Default)]
pub struct ImportMap { imports: Table, scopes: Vec<(String, Table)> }

/// Longest name first, so `lib/` can't hide `lib/sub/`.
fn table(v: Option<&serde_json::Value>, base: &Url) -> Table {
    let at = |s: &str| if s.starts_with('/') || s.starts_with("./") || s.starts_with("../") { base.join(s).ok() } else { Url::parse(s).ok() };
    let mut out: Table = v.and_then(|v| v.as_object()).into_iter().flatten().filter(|(k, _)| !k.is_empty()).map(|(k, v)| {
        let to = v.as_str().and_then(at).map(String::from).filter(|t| !k.ends_with('/') || t.ends_with('/'));
        (at(k).map(String::from).unwrap_or_else(|| k.clone()), to)
    }).collect();
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}
/// None: not named here. Some(None): named, but with no usable URL.
fn find(t: &Table, spec: &str) -> Option<Option<String>> {
    if let Some((_, to)) = t.iter().find(|(k, _)| k == spec) { return Some(to.clone()) }
    let (k, to) = t.iter().find(|(k, _)| k.ends_with('/') && spec.starts_with(k.as_str()))?;
    Some(to.as_ref().and_then(|to| Url::parse(to).ok()?.join(&spec[k.len()..]).ok()).map(String::from).filter(|u| u.starts_with(to.as_deref().unwrap_or(""))))
}
impl ImportMap {
    /// Adds a map to those already there; a name keeps its first meaning.
    pub fn add(&mut self, json: &str, base: &str) -> Result<(), String> {
        let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("import map is not valid JSON: {e}"))?;
        let base = Url::parse(base).map_err(|e| format!("import map has no base URL: {e}"))?;
        let merge = |old: &mut Table, new: Table| {
            for (k, to) in new { if !old.iter().any(|(o, _)| *o == k) { old.push((k, to)) } }
            old.sort_by(|a, b| b.0.cmp(&a.0));
        };
        merge(&mut self.imports, table(v.get("imports"), &base));
        for (scope, t) in v.get("scopes").and_then(|s| s.as_object()).into_iter().flatten() {
            let Ok(scope) = base.join(scope).map(String::from) else { continue };
            let t = table(Some(t), &base);
            match self.scopes.iter_mut().find(|(s, _)| *s == scope) { Some((_, old)) => merge(old, t), None => self.scopes.push((scope, t)) }
        }
        self.scopes.sort_by(|a, b| b.0.cmp(&a.0));
        Ok(())
    }
    pub fn lookup(&self, importer: &str, spec: &str) -> Option<Option<String>> {
        let absolute = if spec.starts_with('/') || spec.starts_with("./") || spec.starts_with("../") { Url::parse(importer).ok().and_then(|b| b.join(spec).ok()).map(String::from) } else { Url::parse(spec).ok().map(String::from) };
        let spec = absolute.as_deref().unwrap_or(spec);
        self.scopes.iter().filter(|(s, _)| importer == s || (s.ends_with('/') && importer.starts_with(s.as_str()))).find_map(|(_, t)| find(t, spec)).or_else(|| find(&self.imports, spec))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn names_prefixes_and_scopes() {
        let mut m = ImportMap::default();
        m.add(r#"{"imports":{"react":"/r.js","lib/":"./lib/","lib/deep/":"https://c.test/d/","bad":5,"https://a.test/old.js":"/new.js"},"scopes":{"/admin/":{"react":"/r2.js"}}}"#, "https://a.test/p/").unwrap();
        m.add(r#"{"imports":{"react":"/later.js","vue":"/v.js"}}"#, "https://a.test/p/").unwrap();
        let at = |from: &str, s: &str| m.lookup(from, s);
        let some = |s: &str| Some(Some(s.to_string()));
        assert_eq!(at("https://a.test/x.js", "react"), some("https://a.test/r.js"));
        assert_eq!(at("https://a.test/admin/x.js", "react"), some("https://a.test/r2.js"));
        assert_eq!(at("https://a.test/x.js", "vue"), some("https://a.test/v.js"));
        assert_eq!(at("https://a.test/x.js", "lib/a.js"), some("https://a.test/p/lib/a.js"));
        assert_eq!(at("https://a.test/x.js", "lib/deep/b.js"), some("https://c.test/d/b.js"));
        assert_eq!(at("https://a.test/x.js", "./old.js"), some("https://a.test/new.js"));
        assert_eq!(at("https://a.test/x.js", "lib/../../../up.js"), Some(None), "a prefix can't be left");
        assert_eq!((at("https://a.test/x.js", "bad"), at("https://a.test/x.js", "none")), (Some(None), None));
        assert!(m.add("{", "https://a.test/").is_err());
    }
}
