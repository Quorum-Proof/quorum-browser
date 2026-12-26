use anvil_sandbox::{is_secret_env_name, scrub_env, seatbelt, Policy};
use std::path::PathBuf;

#[test]
fn detects_secret_env_names_and_preserves_benign_ones() {
    for secret in [
        "AWS_SECRET_ACCESS_KEY",
        "AWS_SESSION_TOKEN",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "GEMINI_API_KEY",
        "GITHUB_TOKEN",
        "gh_token",
        "DATABASE_URL",
        "PGPASSWORD",
        "MY_APP_PASSWORD",
        "CLIENT_SECRET",
        "STRIPE_KEY",
        "SSH_AUTH_SOCK",
        "CUSTOM_BEARER_VALUE",
        "ANVIL_AUTH_TOKEN",
        "OAUTH_REFRESH",
        "CSRF_KEY",
        "SESSION_COOKIE",
        "SIGNING_KEY_PEM",
        "DBUS_SESSION_BUS_ADDRESS",
        "GOOGLE_APPLICATION_CREDENTIALS",
    ] {
        assert!(is_secret_env_name(secret), "expected secret: {secret}");
    }

    for benign in [
        "",
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "LANG",
        "LC_ALL",
        "TERM",
        "TZ",
        "TMPDIR",
        "DISPLAY",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "CURL_CA_BUNDLE",
        "FONTCONFIG_PATH",
        "RUST_BACKTRACE",
        "ANVIL_SANDBOX_MODE",
    ] {
        assert!(!is_secret_env_name(benign), "expected benign: {benign}");
    }
}

#[test]
fn scrub_env_removes_secrets_only() {
    let secret_key = "ANVIL_TEST_FAKE_API_TOKEN";
    let benign_key = "ANVIL_TEST_KEEP_ME_PLAIN";
    std::env::set_var(secret_key, "placeholder-not-real");
    std::env::set_var(benign_key, "hello");

    let removed = scrub_env();
    assert!(removed.contains(&secret_key.to_string()));
    assert!(!removed.contains(&benign_key.to_string()));
    assert!(std::env::var_os(secret_key).is_none());
    assert_eq!(std::env::var(benign_key).as_deref(), Ok("hello"));

    std::env::remove_var(benign_key);
}

#[test]
fn seatbelt_profile_denies_default_and_escapes_hostile_paths() {
    let policy = Policy {
        read: vec![PathBuf::from("/tmp/ro\"with\\quote\nand\0nul")],
        write: vec![PathBuf::from("/tmp/rw-dir")],
        network: false,
    };
    let sb = seatbelt::build_profile(&policy);
    assert!(sb.contains("(version 1)"));
    assert!(sb.contains("(deny default)"));
    assert!(sb.contains("(deny process-exec)"));
    assert!(sb.contains("(deny process-fork)"));
    assert!(sb.contains("(allow dynamic-code-generation)"));
    assert!(sb.contains("(deny network*)"));
    assert!(!sb.contains("(allow network-outbound"));
    assert!(!sb.contains("/private/var/run/mDNSResponder"));
    assert!(!sb.contains('\0'));
    assert!(sb.contains(r#""/tmp/ro\"with\\quote\nandnul""#));
    assert!(sb.contains("(allow file-write*"));
    assert!(sb.contains("/tmp/rw-dir"));

    let net_policy = Policy {
        read: vec![],
        write: vec![],
        network: true,
    };
    let sb_net = seatbelt::build_profile(&net_policy);
    assert!(sb_net.contains("(allow network-outbound (remote ip))"));
    assert!(sb_net.contains("(allow network-inbound (local ip))"));
    assert!(sb_net.contains("(allow network-bind (local ip))"));
    assert!(sb_net.contains("/private/var/run/mDNSResponder"));
    assert!(!sb_net.contains("(deny network*)"));
}
