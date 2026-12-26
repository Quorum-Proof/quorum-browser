//! Script request policy carried through every HTTP hop. It is never serialized as headers.
use crate::{Error, ErrorKind, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchMode {
    Cors,
    SameOrigin,
    NoCors,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialsMode {
    SameOrigin,
    Include,
    Omit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirectMode {
    Follow,
    Error,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheMode {
    Default,
    NoStore,
    Reload,
    NoCache,
    ForceCache,
    OnlyIfCached,
}

#[derive(Debug, Clone)]
pub struct FetchPolicy {
    pub client_origin: String,
    pub mode: FetchMode,
    pub credentials: CredentialsMode,
    pub redirect: RedirectMode,
    pub cache: CacheMode,
    /// A redirect to a different origin cannot inherit preflight approval.
    pub needs_preflight: bool,
}

/// Both redirect responses in the transport and final responses at the script
/// boundary must satisfy the same single-origin, single-credentials check.
pub fn check_cors_headers(
    headers: &[(String, String)],
    origin: &str,
    credentials: CredentialsMode,
) -> Result<()> {
    let one = |name: &str| {
        let mut values = headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name));
        let value = values.next()?.1.trim_matches([' ', '\t']);
        values.next().is_none().then_some(value)
    };
    let allow = one("access-control-allow-origin").ok_or_else(|| {
        Error::new(
            ErrorKind::Blocked,
            "CORS: missing or multiple Access-Control-Allow-Origin headers",
        )
    })?;
    if allow != origin && !(allow == "*" && credentials != CredentialsMode::Include) {
        return Err(Error::new(ErrorKind::Blocked, "CORS: origin not allowed"));
    }
    if credentials == CredentialsMode::Include
        && one("access-control-allow-credentials") != Some("true")
    {
        return Err(Error::new(
            ErrorKind::Blocked,
            "CORS: missing Access-Control-Allow-Credentials: true",
        ));
    }
    Ok(())
}
