use anvil_lanes::history::{load_history, HistoryPolicy};
use anvil_lanes::rerank::{apply_ranks, compute_ranks, parse_race_jsonl, rerank_toml};
use anvil_lanes::{
    judge_output, load_lanes, run_with_options, Lane, RunOptions, Verdict, Want, Job,
};
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;
use tempfile::TempDir;

const GOOD_HTML: &str = r#"<!doctype html>
<html><head><title>Example Article</title></head>
<body>
  <main>
    <h1>Welcome to Example</h1>
    <p>This is a complete rendered article with enough visible text to pass every thinness check cleanly.</p>
    <p>Pricing starts at twenty dollars per month for small teams.</p>
  </main>
</body></html>"#;

fn make_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    let mut file = fs::File::create(&path).expect("create script");
    writeln!(file, "#!/bin/sh\n{body}").expect("write script");
    drop(file);
    let mut perms = fs::metadata(&path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).expect("chmod");
    path
}

fn script_lane(name: &str, script: &Path, extra_args: &[&str], rank: f64) -> Lane {
    let mut command = vec![script.to_string_lossy().into_owned()];
    command.extend(extra_args.iter().map(|s| (*s).to_string()));
    Lane {
        name: name.to_string(),
        command,
        wants: vec![Want::Html],
        enabled: true,
        trusted_with_logins: false,
        rank,
    }
}

fn basic_opts(hist_path: PathBuf) -> RunOptions {
    RunOptions {
        history_path: Some(hist_path),
        ..RunOptions::default()
    }
}

fn job(url: &str, want: Want, must_contain: &[&str], timeout_ms: u64) -> Job {
    Job {
        url: url.to_string(),
        want,
        must_contain: must_contain.iter().map(|s| (*s).to_string()).collect(),
        timeout_ms,
    }
}

fn build_png(width: u32, height: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
    assert_eq!(pixels.len(), (width * height) as usize);
    let mut raw = Vec::with_capacity((width as usize * 4 + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(0); // filter None
        for x in 0..width as usize {
            raw.extend_from_slice(&pixels[y * width as usize + x]);
        }
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&raw).expect("zlib write");
    let compressed = encoder.finish().expect("zlib finish");

    let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA, non-interlaced
    push_chunk(&mut out, b"IHDR", &ihdr);
    push_chunk(&mut out, b"IDAT", &compressed);
    push_chunk(&mut out, b"IEND", &[]);
    out
}

fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&0u32.to_be_bytes()); // CRC skipped by our bounded inspector
}

fn pid_alive(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

#[test]
fn ships_valid_lanes_toml_with_expected_rows_and_login_policy() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let toml_path = manifest_dir.join("../../lanes.toml");
    let lanes = load_lanes(&toml_path).expect("parse lanes.toml");

    let is_chrome = |l: &anvil_lanes::Lane| l.name.starts_with("chrome");
    assert!(lanes.iter().any(|l| l.name == "anvil" && l.enabled));
    assert!(lanes.iter().all(|l| l.trusted_with_logins == is_chrome(l)), "logins are for Chrome only");
    assert!(lanes.iter().all(|l| !l.command.iter().any(|a| a.contains("9222"))));
    for name in ["blood-browser", "obscura", "lightpanda"] {
        let lane = lanes.iter().find(|l| l.name == name).unwrap();
        assert!(!lane.enabled, "{name} is unaudited and runs without our sandbox");
        assert!(lane.command.iter().any(|a| a == "{url}"));
    }
    for want in [Want::Html, Want::Screenshot] {
        let last = lanes.iter().filter(|l| l.enabled && l.wants.contains(&want)).max_by(|a, b| a.rank.total_cmp(&b.rank)).unwrap();
        assert!(is_chrome(last), "Chrome is the last resort for {want:?}");
    }
    for chrome in lanes.iter().filter(|l| is_chrome(l)) {
        assert!(chrome.command.iter().any(|a| a == "--headless"));
        assert!(chrome.command.iter().any(|a| a == "--user-data-dir={profile}"), "a fresh profile every time");
    }
}

#[test]
fn falls_through_crashing_empty_thin_slow_flooding_to_good_lane() {
    let dir = TempDir::new().unwrap();
    let hist = dir.path().join("history.json");

    let crash = make_script(dir.path(), "crash.sh", "echo 'boom' >&2\nexit 17");
    let empty = make_script(dir.path(), "empty.sh", "exit 0");
    let thin = make_script(
        dir.path(),
        "thin.sh",
        "printf '<html><head><title>SPA</title></head><body><div id=\"root\"></div><script src=\"/app.js\"></script></body></html>'",
    );
    let slow = make_script(dir.path(), "slow.sh", "sleep 5");
    let flood = make_script(dir.path(), "flood.sh", "yes 'AAAAAAAAAAAAAAAAAAAA'");
    let good = make_script(
        dir.path(),
        "good.sh",
        &format!("cat <<'EOF'\n{GOOD_HTML}\nEOF"),
    );

    let lanes = vec![
        script_lane("crash", &crash, &["{url}"], 1.0),
        script_lane("empty", &empty, &["{url}"], 2.0),
        script_lane("thin", &thin, &["{url}"], 3.0),
        script_lane("slow", &slow, &["{url}"], 4.0),
        script_lane("flood", &flood, &["{url}"], 5.0),
        script_lane("good", &good, &["{url}"], 6.0),
    ];

    let mut opts = basic_opts(hist);
    opts.max_output_bytes = 64 * 1024;
    let outcome = run_with_options(
        &job("https://example.com/page", Want::Html, &["Pricing starts"], 250),
        &lanes,
        &opts,
    )
    .expect("run should succeed");

    assert!(outcome.ok);
    assert_eq!(outcome.lane.as_deref(), Some("good"));
    assert_eq!(outcome.attempts.len(), 6);
    assert!(matches!(&outcome.attempts[0].verdict, Verdict::Failed(m) if m.contains("exit code 17")));
    assert!(matches!(&outcome.attempts[1].verdict, Verdict::Failed(m) if m.contains("empty")));
    assert!(matches!(&outcome.attempts[2].verdict, Verdict::Thin(m) if m.contains("app shell")));
    assert!(matches!(&outcome.attempts[3].verdict, Verdict::Failed(m) if m.contains("timed out")));
    assert!(matches!(&outcome.attempts[4].verdict, Verdict::Failed(m) if m.contains("exceeded limit")));
    assert_eq!(outcome.attempts[5].verdict, Verdict::Good);
    assert!(String::from_utf8_lossy(&outcome.body).contains("Welcome to Example"));
    assert!(outcome.attempts[5].peak_mb >= 0.0);
}

#[test]
fn stops_immediately_on_blocked_verdict_without_trying_next_lane() {
    let dir = TempDir::new().unwrap();
    let hist = dir.path().join("history.json");
    let marker = dir.path().join("next_lane_ran");

    let blocked = make_script(
        dir.path(),
        "blocked.sh",
        "printf '<html><head><title>Just a moment...</title></head><body><p>Checking your browser before accessing example.com. Please verify you are human.</p><div id=\"cf-challenge-running\"></div></body></html>'",
    );
    let good = make_script(
        dir.path(),
        "good.sh",
        &format!("touch '{}'\ncat <<'EOF'\n{GOOD_HTML}\nEOF", marker.display()),
    );

    let lanes = vec![
        script_lane("blocked", &blocked, &["{url}"], 1.0),
        script_lane("good", &good, &["{url}"], 2.0),
    ];

    let outcome = run_with_options(
        &job("https://example.com/", Want::Html, &[], 2_000),
        &lanes,
        &basic_opts(hist),
    )
    .expect("blocked returns Outcome, not Err");

    assert!(!outcome.ok);
    assert!(outcome.lane.is_none());
    assert_eq!(outcome.attempts.len(), 1);
    assert!(matches!(outcome.attempts[0].verdict, Verdict::Blocked(_)));
    assert!(!marker.exists(), "must never run another lane after Blocked");
}

#[test]
fn kills_process_group_including_background_grandchild() {
    let dir = TempDir::new().unwrap();
    let hist = dir.path().join("history.json");
    let pid_file = dir.path().join("grandchild.pid");

    let spawner = make_script(
        dir.path(),
        "spawn_child.sh",
        &format!(
            "sleep 30 </dev/null >/dev/null 2>&1 &\necho $! > '{}'\ncat <<'EOF'\n{GOOD_HTML}\nEOF",
            pid_file.display()
        ),
    );
    let lanes = vec![script_lane("spawner", &spawner, &["{url}"], 1.0)];

    let outcome = run_with_options(
        &job("https://example.com/", Want::Html, &[], 2_000),
        &lanes,
        &basic_opts(hist),
    )
    .expect("run ok");
    assert!(outcome.ok);

    let pid_text = fs::read_to_string(&pid_file).expect("grandchild pid file");
    let gpid: i32 = pid_text.trim().parse().expect("valid pid");
    // Give the kernel a brief moment to reap the killed grandchild.
    for _ in 0..20 {
        if !pid_alive(gpid) {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    assert!(!pid_alive(gpid), "grandchild process {gpid} should be killed with its group");
}

#[test]
fn isolates_temp_folder_and_supports_out_and_profile_placeholders() {
    let dir = TempDir::new().unwrap();
    let hist = dir.path().join("history.json");
    let recorded_paths = dir.path().join("paths.txt");

    let writer = make_script(
        dir.path(),
        "writer.sh",
        &format!(
            "printf '%s\\n%s\\n%s\\n' \"$1\" \"$2\" \"$3\" > '{}'\ncat <<'EOF' > \"$1\"\n{GOOD_HTML}\nEOF",
            recorded_paths.display()
        ),
    );
    let lanes = vec![script_lane(
        "writer",
        &writer,
        &["{out}", "{profile}", "{want}", "{url}"],
        1.0,
    )];

    let outcome = run_with_options(
        &job("https://example.com/", Want::Html, &["Welcome"], 2_000),
        &lanes,
        &basic_opts(hist),
    )
    .expect("run ok");
    assert!(outcome.ok);
    assert!(String::from_utf8_lossy(&outcome.body).contains("Welcome to Example"));

    let text = fs::read_to_string(&recorded_paths).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[2], "html");
    assert!(!Path::new(lines[0]).exists(), "out file temp dir should be deleted");
    assert!(!Path::new(lines[1]).exists(), "profile temp dir should be deleted");
}

#[test]
fn enforces_out_file_size_limit() {
    let dir = TempDir::new().unwrap();
    let hist = dir.path().join("history.json");

    let big_out = make_script(
        dir.path(),
        "big_out.sh",
        "head -c 200000 /dev/zero > \"$1\"",
    );
    let lanes = vec![script_lane("big", &big_out, &["{out}", "{url}"], 1.0)];

    let mut opts = basic_opts(hist);
    opts.max_output_bytes = 32 * 1024;
    let outcome = run_with_options(
        &job("https://example.com/", Want::Html, &[], 2_000),
        &lanes,
        &opts,
    )
    .expect("run returns outcome");

    assert!(!outcome.ok);
    assert!(matches!(&outcome.attempts[0].verdict, Verdict::Failed(m) if m.contains("exceeded limit")));
}

#[test]
fn validates_url_and_never_uses_shell() {
    let dir = TempDir::new().unwrap();
    let hist = dir.path().join("history.json");
    let pwned = dir.path().join("pwned");
    let echo_url = make_script(
        dir.path(),
        "echo_url.sh",
        &format!("printf '<html><body><h1>Received URL</h1><p>This page confirms the lane received a literal safe argument without executing anything at all.</p><p>%s</p></body></html>' \"$1\""),
    );
    let lanes = vec![script_lane("echo", &echo_url, &["{url}"], 1.0)];

    for bad in [
        "",
        "-h",
        "--dump-dom",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "ftp://example.com/file",
        "https://example.com/\n--evil",
        " https://example.com/",
    ] {
        let err = run_with_options(&job(bad, Want::Html, &[], 1_000), &lanes, &basic_opts(hist.clone()));
        assert!(err.is_err(), "expected error for bad url {bad:?}");
    }

    let sneaky = format!("https://example.com/?q=$(touch+{})&x=1;echo+hi", pwned.display());
    let outcome = run_with_options(&job(&sneaky, Want::Html, &[], 2_000), &lanes, &basic_opts(hist))
        .expect("https url with shell chars should succeed safely");
    assert!(outcome.ok);
    assert!(!pwned.exists(), "shell metacharacters in url must never execute");
}

#[test]
fn login_jobs_only_reach_trusted_lanes() {
    let dir = TempDir::new().unwrap();
    let hist = dir.path().join("history.json");
    let untrusted_marker = dir.path().join("untrusted_ran");

    let untrusted = make_script(
        dir.path(),
        "untrusted.sh",
        &format!("touch '{}'\ncat <<'EOF'\n{GOOD_HTML}\nEOF", untrusted_marker.display()),
    );
    let trusted = make_script(
        dir.path(),
        "trusted.sh",
        &format!("cat <<'EOF'\n{GOOD_HTML}\nEOF"),
    );

    let mut trusted_lane = script_lane("chrome-fake", &trusted, &["{url}"], 100.0);
    trusted_lane.trusted_with_logins = true;
    let lanes = vec![script_lane("fast-untrusted", &untrusted, &["{url}"], 1.0), trusted_lane];

    let mut opts = basic_opts(hist);
    opts.with_logins = true;
    let outcome = run_with_options(&job("https://example.com/", Want::Html, &[], 2_000), &lanes, &opts)
        .expect("trusted lane runs");

    assert!(outcome.ok, "trusted lane did not complete: {:?}", outcome.attempts);
    assert_eq!(outcome.lane.as_deref(), Some("chrome-fake"));
    assert_eq!(outcome.attempts.len(), 1);
    assert!(!untrusted_marker.exists(), "untrusted lane must never run for login jobs");
}

#[test]
fn learns_failures_per_host_skips_and_retries_after_cooldown() {
    let dir = TempDir::new().unwrap();
    let hist_path = dir.path().join("history.json");
    let fail_script = make_script(dir.path(), "fail.sh", "exit 1");
    let good_script = make_script(
        dir.path(),
        "good.sh",
        &format!("cat <<'EOF'\n{GOOD_HTML}\nEOF"),
    );

    let lanes = vec![
        script_lane("flaky", &fail_script, &["{url}"], 1.0),
        script_lane("backup", &good_script, &["{url}"], 2.0),
    ];

    let base_time = 1_750_000_000u64;
    let policy = HistoryPolicy {
        fail_threshold: 3,
        retry_after_secs: 7 * 24 * 60 * 60,
    };

    for i in 0..3 {
        let opts = RunOptions {
            history_path: Some(hist_path.clone()),
            history_policy: policy.clone(),
            now_unix_secs: Some(base_time + i),
            ..RunOptions::default()
        };
        let out = run_with_options(&job("https://alpha.example/", Want::Html, &[], 1_000), &lanes, &opts)
            .unwrap();
        assert_eq!(out.attempts.len(), 2, "flaky runs before threshold");
    }

    // 4th run on same host skips flaky.
    let opts_skip = RunOptions {
        history_path: Some(hist_path.clone()),
        history_policy: policy.clone(),
        now_unix_secs: Some(base_time + 3600),
        ..RunOptions::default()
    };
    let out_skip = run_with_options(&job("https://alpha.example/", Want::Html, &[], 1_000), &lanes, &opts_skip)
        .unwrap();
    assert_eq!(out_skip.attempts.len(), 1);
    assert_eq!(out_skip.attempts[0].lane, "backup");

    // Different host still tries flaky.
    let out_other = run_with_options(&job("https://beta.example/", Want::Html, &[], 1_000), &lanes, &opts_skip)
        .unwrap();
    assert_eq!(out_other.attempts.len(), 2);
    assert_eq!(out_other.attempts[0].lane, "flaky");

    // After 7 days on alpha.example, flaky gets another chance.
    let opts_retry = RunOptions {
        history_path: Some(hist_path.clone()),
        history_policy: policy,
        now_unix_secs: Some(base_time + 8 * 24 * 60 * 60),
        ..RunOptions::default()
    };
    let out_retry = run_with_options(&job("https://alpha.example/", Want::Html, &[], 1_000), &lanes, &opts_retry)
        .unwrap();
    assert_eq!(out_retry.attempts.len(), 2);
    assert_eq!(out_retry.attempts[0].lane, "flaky");

    let saved = load_history(&hist_path).unwrap();
    assert_eq!(saved.entries["alpha.example"]["flaky"].consecutive_failures, 4);
}

#[test]
fn judges_js_walls_thin_ratio_screenshots_and_must_contain() {
    let html_job = job("https://example.com/", Want::Html, &[], 1_000);

    // JS-required shell.
    let js_wall = b"<html><body><noscript>You need to enable JavaScript to run this app.</noscript></body></html>";
    assert!(matches!(judge_output(&html_job, js_wall), Verdict::Thin(_)));

    // Real SSR page with <noscript> warning should still be Good!
    let ssr_with_noscript = format!(
        "<html><body><noscript>You need to enable JavaScript to run this app.</noscript><article>{}</article></body></html>",
        "Real rendered server-side article content that is clearly visible to users. ".repeat(12)
    );
    assert_eq!(judge_output(&html_job, ssr_with_noscript.as_bytes()), Verdict::Good);

    // Huge HTML with tiny visible text.
    let bloated = format!(
        "<html><head><style>{}</style></head><body><p>Short stub text here.</p></body></html>",
        "body{color:red}".repeat(400)
    );
    assert!(matches!(judge_output(&html_job, bloated.as_bytes()), Verdict::Thin(_)));

    // must_contain check ignores hidden script text.
    let must_job = job("https://example.com/", Want::Html, &["SecretPrice"], 1_000);
    let hidden_only = format!(
        "<html><body><script>var x='SecretPrice';</script><p>{}</p></body></html>",
        "Visible paragraph text without the required token. ".repeat(5)
    );
    assert!(matches!(judge_output(&must_job, hidden_only.as_bytes()), Verdict::Thin(_)));

    // Screenshots: blank white, transparent, corrupt, non-PNG, two-color.
    let shot_job = job("https://example.com/", Want::Screenshot, &[], 1_000);
    let white = build_png(8, 8, &[[255, 255, 255, 255]; 64]);
    assert!(matches!(judge_output(&shot_job, &white), Verdict::Thin(_)));

    let transparent = build_png(8, 8, &[[0, 0, 0, 0]; 64]);
    assert!(matches!(judge_output(&shot_job, &transparent), Verdict::Thin(_)));

    let mut two_color_px = vec![[255u8, 255, 255, 255]; 64];
    for px in &mut two_color_px[32..] {
        *px = [20, 80, 200, 255];
    }
    let two_color = build_png(8, 8, &two_color_px);
    assert_eq!(judge_output(&shot_job, &two_color), Verdict::Good);

    assert!(matches!(judge_output(&shot_job, &two_color[..20]), Verdict::Failed(_)));
    assert!(matches!(judge_output(&shot_job, b"<html>not a png</html>"), Verdict::Failed(_)));

    // Deeply nested hostile HTML must not panic.
    let nested = format!("{}<p>ok</p>{}", "<div>".repeat(5000), "</div>".repeat(5000));
    let _ = judge_output(&html_job, nested.as_bytes());
}

#[test]
fn rerank_scores_race_jsonl_and_updates_toml_preserving_comments() {
    let jsonl = r#"
{"lane":"fast-good","url":"https://a.example","ms":120,"peak_mb":40,"text_recall":1.0,"ok":true}
{"lane":"fast-good","url":"https://b.example","ms":180,"peak_mb":50,"text_recall":0.98,"ok":true}
{"lane":"slow-good","url":"https://a.example","ms":2400,"peak_mb":480,"text_recall":1.0,"ok":true}
{"lane":"bad-lane","url":"https://a.example","ms":40,"peak_mb":null,"text_recall":null,"ok":false}
{"lane":"bad-lane","url":"https://b.example","ms":999999,"peak_mb":20,"text_recall":0.2,"ok":true}
"#;
    let rows = parse_race_jsonl(jsonl).expect("parse jsonl");
    let scores = compute_ranks(&rows);
    assert_eq!(scores.len(), 3);
    assert_eq!(scores[0].lane, "fast-good");
    assert_eq!(scores[1].lane, "slow-good");
    assert_eq!(scores[2].lane, "bad-lane");
    assert!(scores[0].rank < scores[1].rank);
    assert!(scores[1].rank < scores[2].rank);

    let toml_in = "\
# header comment
[[lane]]
name = \"slow-good\"
command = [\"slow\", \"{url}\"]
wants = [\"html\"]
enabled = true
trusted_with_logins = false
rank = 1.0

[[lane]]
name = \"fast-good\"
command = [\"fast\", \"{url}\"]
wants = [\"html\"]
enabled = true
trusted_with_logins = false
rank = 9.0

[[lane]]
name = \"chrome\"
command = [\"google-chrome\", \"--headless\", \"--dump-dom\", \"{url}\"]
wants = [\"html\"]
enabled = true
trusted_with_logins = true
rank = 100.0
";
    let mut parsed = anvil_lanes::parse_lanes(toml_in).unwrap();
    apply_ranks(&mut parsed, &scores);
    assert_eq!(parsed.iter().find(|l| l.name == "chrome").unwrap().rank, 100.0);

    let updated = rerank_toml(toml_in, &scores).expect("rerank toml");
    assert!(updated.contains("# header comment"));
    let reparsed = anvil_lanes::parse_lanes(&updated).expect("reparsed");
    let fast_rank = reparsed.iter().find(|l| l.name == "fast-good").unwrap().rank;
    let slow_rank = reparsed.iter().find(|l| l.name == "slow-good").unwrap().rank;
    let chrome_rank = reparsed.iter().find(|l| l.name == "chrome").unwrap().rank;
    assert!(fast_rank < slow_rank);
    assert_eq!(chrome_rank, 100.0);

    // Exercise the rerank CLI binary too.
    let dir = TempDir::new().unwrap();
    let jsonl_path = dir.path().join("race.jsonl");
    let toml_path = dir.path().join("lanes.toml");
    fs::write(&jsonl_path, jsonl).unwrap();
    fs::write(&toml_path, toml_in).unwrap();
    let bin = env!("CARGO_BIN_EXE_rerank");
    let status = Command::new(bin)
        .args([jsonl_path.to_str().unwrap(), "--lanes", toml_path.to_str().unwrap(), "--write"])
        .status()
        .expect("run rerank bin");
    assert!(status.success());
    let after = load_lanes(&toml_path).unwrap();
    assert!(
        after.iter().find(|l| l.name == "fast-good").unwrap().rank
            < after.iter().find(|l| l.name == "slow-good").unwrap().rank
    );
}

#[test]
fn filters_disabled_and_mismatched_wants_and_does_not_penalize_blocked() {
    let dir = TempDir::new().unwrap();
    let hist_path = dir.path().join("history.json");
    let marker = dir.path().join("should_not_run");

    let noop = make_script(dir.path(), "noop.sh", &format!("touch '{}'", marker.display()));
    let blocked = make_script(
        dir.path(),
        "blocked.sh",
        "printf '<html><head><title>Access Denied</title></head><body><p>You have been blocked. Request unsuccessful. Incapsula incident id: 123</p></body></html>'",
    );
    let md_good = make_script(
        dir.path(),
        "md.sh",
        "printf '# Heading\\n\\nThis is a markdown article with plenty of readable content for the test.'",
    );

    let mut disabled = script_lane("disabled", &noop, &["{url}"], 0.1);
    disabled.enabled = false;
    disabled.wants = vec![Want::Markdown];

    let wrong_want = script_lane("html-only", &noop, &["{url}"], 0.2);
    let mut md_lane = script_lane("md-lane", &md_good, &["{url}"], 1.0);
    md_lane.wants = vec![Want::Markdown];

    let out = run_with_options(
        &job("https://md.example/", Want::Markdown, &["Heading"], 2_000),
        &[disabled, wrong_want, md_lane],
        &basic_opts(hist_path.clone()),
    )
    .expect("md lane succeeds");
    assert!(out.ok);
    assert_eq!(out.lane.as_deref(), Some("md-lane"));
    assert_eq!(out.attempts.len(), 1);
    assert!(!marker.exists());

    // Blocked verdict must not increment consecutive_failures even after 4 hits.
    let block_lanes = vec![script_lane("wall", &blocked, &["{url}"], 1.0)];
    for i in 0..4 {
        let opts = RunOptions {
            history_path: Some(hist_path.clone()),
            now_unix_secs: Some(1_750_000_000 + i),
            ..RunOptions::default()
        };
        let res = run_with_options(&job("https://wall.example/", Want::Html, &[], 2_000), &block_lanes, &opts)
            .unwrap();
        assert!(matches!(res.attempts[0].verdict, Verdict::Blocked(_)));
    }
    let saved = load_history(&hist_path).unwrap();
    let stats = &saved.entries["wall.example"]["wall"];
    assert_eq!(stats.consecutive_failures, 0);
    assert_eq!(stats.failures, 0);
    assert_eq!(stats.last_verdict, "blocked");
}

#[test]
fn handles_corrupt_history_and_huge_png_ihdr_without_panic() {
    let dir = TempDir::new().unwrap();
    let hist_path = dir.path().join("corrupt.json");
    fs::write(&hist_path, "{not valid json").unwrap();

    let good = make_script(
        dir.path(),
        "good.sh",
        &format!("cat <<'EOF'\n{GOOD_HTML}\nEOF"),
    );
    let lanes = vec![script_lane("good", &good, &["{url}"], 1.0)];
    let out = run_with_options(
        &job("https://example.com/", Want::Html, &[], 2_000),
        &lanes,
        &basic_opts(hist_path),
    )
    .expect("corrupt history should not crash run");
    assert!(out.ok);

    // Huge PNG dimensions must be rejected without allocating.
    let mut bomb = vec![137, 80, 78, 71, 13, 10, 26, 10];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&100_000u32.to_be_bytes());
    ihdr.extend_from_slice(&100_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_chunk(&mut bomb, b"IHDR", &ihdr);
    push_chunk(&mut bomb, b"IDAT", &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01]);
    push_chunk(&mut bomb, b"IEND", &[]);
    let shot_job = job("https://example.com/", Want::Screenshot, &[], 1_000);
    assert!(matches!(judge_output(&shot_job, &bomb), Verdict::Failed(_)));

    // Screenshot jobs with must_contain fail explicitly as Unsupported.
    let bad_shot_job = job("https://example.com/", Want::Screenshot, &["Price"], 1_000);
    let err = run_with_options(&bad_shot_job, &lanes, &RunOptions { disable_history: true, ..RunOptions::default() });
    assert!(err.is_err());

    // Invalid race JSONL returns error from rerank binary.
    let bad_jsonl = dir.path().join("bad.jsonl");
    fs::write(&bad_jsonl, "{bad json\n").unwrap();
    let bin = env!("CARGO_BIN_EXE_rerank");
    let status = Command::new(bin).arg(&bad_jsonl).status().expect("run rerank");
    assert!(!status.success());
}

#[test]
fn catches_fast_exiting_stdout_flooder() {
    let dir = TempDir::new().unwrap();
    let hist_path = dir.path().join("history.json");
    let flood_fast = make_script(dir.path(), "flood_fast.sh", "head -c 200000 /dev/zero | tr '\\0' 'A'");
    let lanes = vec![script_lane("flood-fast", &flood_fast, &["{url}"], 1.0)];

    let mut opts = basic_opts(hist_path);
    opts.max_output_bytes = 32 * 1024;
    let out = run_with_options(&job("https://example.com/", Want::Html, &[], 2_000), &lanes, &opts)
        .expect("run returns outcome");
    assert!(!out.ok);
    assert!(matches!(&out.attempts[0].verdict, Verdict::Failed(m) if m.contains("exceeded limit")));
}
