//! Removes secret-like environment variables before loading untrusted content.

const EXACT_OR_PREFIXES: &[&str] = &[
    "AWS_",
    "AZURE_",
    "GCP_",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GOOGLE_API_KEY",
    "ANTHROPIC_",
    "OPENAI_",
    "GEMINI_",
    "CLAUDE_CODE_",
    "GITHUB_TOKEN",
    "GH_TOKEN",
    "GITLAB_TOKEN",
    "NPM_TOKEN",
    "CARGO_REGISTRY_TOKEN",
    "PYPI_TOKEN",
    "STRIPE_",
    "TWILIO_",
    "SENDGRID_",
    "SLACK_",
    "DISCORD_",
    "DATABASE_URL",
    "REDIS_URL",
    "PGPASSWORD",
    "MYSQL_PWD",
    "SSH_AUTH_SOCK",
    "SSH_AGENT_PID",
    "GPG_AGENT_INFO",
    "DBUS_SESSION_BUS_ADDRESS",
    "NETLIFY_AUTH_TOKEN",
    "CLOUDFLARE_API_",
    "CF_API_",
    "VERCEL_TOKEN",
];

const SUBSTRINGS: &[&str] = &[
    "SECRET",
    "TOKEN",
    "PASSWORD",
    "PASSWD",
    "API_KEY",
    "APIKEY",
    "PRIVATE_KEY",
    "PRIV_KEY",
    "CREDENTIAL",
    "ACCESS_KEY",
    "AUTH_KEY",
    "CLIENT_SECRET",
    "BEARER",
    "OAUTH",
    "SESSION_ID",
    "SIGNING_KEY",
    "ENCRYPTION_KEY",
    "MASTER_KEY",
    "LICENSE_KEY",
    "WEBHOOK_URL",
    "CONNECTION_STRING",
    "COOKIE",
    "CSRF",
    "AUTH_HEADER",
];

/// Returns true when an environment variable name looks like it could hold a secret or credential.
pub fn is_secret_env_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let upper = name.to_ascii_uppercase();
    // Exact public certificate / fontconfig / locale pointers are not secrets.
    if matches!(
        upper.as_str(),
        "SSL_CERT_FILE" | "SSL_CERT_DIR" | "REQUESTS_CA_BUNDLE" | "CURL_CA_BUNDLE" | "NODE_EXTRA_CA_CERTS"
    ) {
        return false;
    }
    EXACT_OR_PREFIXES
        .iter()
        .any(|p| if p.ends_with('_') { upper.starts_with(p) } else { upper == *p })
        || SUBSTRINGS.iter().any(|s| upper.contains(s))
}

/// Removes secret-like environment variables from the current process and returns their sorted names.
/// Call while single-threaded, before spawning worker threads.
pub fn scrub_env() -> Vec<String> {
    let mut removed: Vec<String> = std::env::vars_os()
        .filter_map(|(k, _)| {
            let s = k.to_string_lossy();
            is_secret_env_name(&s).then(|| k.into_string().unwrap_or_else(|o| o.to_string_lossy().into_owned()))
        })
        .collect();
    removed.sort();
    for name in &removed {
        std::env::remove_var(name);
    }
    removed
}
