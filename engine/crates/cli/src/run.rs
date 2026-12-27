use crate::args::{self, Command, OpenOptions, PageCmd, PageOptions, Reach, ServeOptions};
use crate::doctor;
use crate::lanes_cfg;
use crate::output::{
    self, ReportPayload, Timings, EXIT_FAILED, EXIT_OK, EXIT_USAGE,
};
use anvil_cdp::CdpConfig;
use anvil_lanes::{Job, Lane, Outcome, Want};
use anvil_sandbox::{Enforced, Policy};
use anvil_types::{PageApi, Result, Viewport};
use serde_json::{json, Value as JsonValue};
use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

pub enum Extracted {
    Text(String),
    Json(JsonValue),
}

pub struct Deps<'a> {
    pub enter_sandbox: &'a dyn Fn(&Policy) -> Result<Enforced>,
    pub make_page: &'a dyn Fn(&PageOptions, PageCmd) -> Result<Box<dyn PageApi>>,
    pub extract: &'a dyn Fn(PageCmd, &str, &str, Viewport, bool) -> Result<Extracted>,
    pub run_lanes: &'a dyn Fn(&Job, &[Lane]) -> Result<Outcome>,
    pub serve_cdp: &'a dyn Fn(CdpConfig, Reach) -> Result<()>,
    pub serve_mcp: &'a dyn Fn() -> Result<()>,
}

pub fn execute<I>(
    args: I,
    deps: &Deps<'_>,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32
where
    I: IntoIterator<Item = OsString>,
{
    let cmd = match args::parse_args(args) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(stderr, "{}", e.message);
            return EXIT_USAGE;
        }
    };

    match cmd {
        Command::Version => {
            let _ = writeln!(stdout, "anvil {}", env!("CARGO_PKG_VERSION"));
            EXIT_OK
        }
        Command::Help(topic) => {
            let text = args::help_text(topic.as_deref());
            match output::write_text_stdout(text, stdout) {
                Ok(()) => EXIT_OK,
                Err(e) => {
                    let _ = writeln!(stderr, "{}", output::format_error(&e));
                    EXIT_FAILED
                }
            }
        }
        Command::Doctor { json } => run_doctor(json, deps, stdout, stderr),
        Command::Prove { quantity,frames,summary }=>crate::flow::prove::command(quantity,frames,summary,stdout,stderr),
        Command::Run { input, web, frames, allow_hosts } => crate::flow::command(&input, web, frames, &allow_hosts, stdout, stderr),
        Command::Mcp => run_mcp(deps, stderr),
        Command::Serve(opts) => run_serve(opts, deps, stderr),
        Command::Open { url, opts } => run_open(&url, &opts, deps, stdout, stderr),
        Command::Page {
            kind,
            url,
            expr,
            opts,
        } => run_page(kind, &url, expr.as_deref(), &opts, deps, stdout, stderr),
    }
}

fn sandbox_policy_for_page(url: &str, out: Option<&Path>) -> Policy {
    let mut read = Vec::new();
    let mut write = Vec::new();
    if let Ok(parsed) = url::Url::parse(url) {
        if parsed.scheme() == "file" {
            if let Ok(p) = parsed.to_file_path() {
                read.push(p);
            }
        }
    }
    if let Some(p) = out {
        let dir = p
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| Path::new(".").to_path_buf());
        write.push(dir);
    }
    Policy {
        read,
        write,
        network: true,
    }
}

fn enter_and_warn(
    policy: &Policy,
    enter: &dyn Fn(&Policy) -> Result<Enforced>,
    stderr: &mut dyn Write,
) -> std::result::Result<(), i32> {
    match enter(policy) {
        Ok(enforced) => {
            if !enforced.files || !enforced.syscalls {
                let mut msg = format!(
                    "warning: sandbox is not fully in force (files: {}, syscalls: {})",
                    if enforced.files { "yes" } else { "no" },
                    if enforced.syscalls { "yes" } else { "no" }
                );
                if !enforced.detail.is_empty() {
                    msg.push_str(": ");
                    msg.push_str(&enforced.detail);
                }
                let _ = writeln!(stderr, "{msg}");
            }
            Ok(())
        }
        Err(err) => {
            let _ = writeln!(stderr, "{}", output::format_error(&err));
            Err(EXIT_FAILED)
        }
    }
}

fn run_doctor(
    json: bool,
    deps: &Deps<'_>,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    let check = || {
        (deps.enter_sandbox)(&Policy {
            read: vec![],
            write: vec![],
            network: true,
        })
    };
    let report = doctor::collect(&check);
    let text = if json {
        serde_json::to_string_pretty(&doctor::format_json(&report)).unwrap_or_else(|_| "{}".into())
    } else {
        doctor::format_plain(&report)
    };
    match output::write_text_stdout(&text, stdout) {
        Ok(()) => EXIT_OK,
        Err(e) => {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            EXIT_FAILED
        }
    }
}

fn run_mcp(deps: &Deps<'_>, stderr: &mut dyn Write) -> i32 {
    let policy = Policy {
        read: vec![],
        write: vec![],
        network: true,
    };
    if let Err(code) = enter_and_warn(&policy, deps.enter_sandbox, stderr) {
        return code;
    }
    match (deps.serve_mcp)() {
        Ok(()) => EXIT_OK,
        Err(e) => {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            EXIT_FAILED
        }
    }
}

fn run_serve(opts: ServeOptions, deps: &Deps<'_>, stderr: &mut dyn Write) -> i32 {
    // Clients name their download folder only after the sandbox is locked, so the root is fixed now.
    // Off unless asked for: Playwright makes its folder in the system temp folder, and opening all of
    // that to a process that runs strangers' pages is the owner's choice (`--downloads /tmp`).
    let download_root = opts.downloads.clone();
    if let Some(Err(e)) = download_root.as_ref().map(std::fs::create_dir_all) {
        let _ = writeln!(stderr, "error: cannot use download folder {}: {e}", download_root.unwrap_or_default().display());
        return EXIT_FAILED;
    }
    let policy = Policy {
        read: vec![],
        write: download_root.iter().cloned().collect(),
        network: true,
    };
    if let Err(code) = enter_and_warn(&policy, deps.enter_sandbox, stderr) {
        return code;
    }
    let _ = writeln!(
        stderr,
        "Starting Anvil DevTools server on 127.0.0.1:{}",
        opts.port
    );
    let cfg = CdpConfig {
        port: opts.port,
        token: opts.token,
        download_root,
    };
    match (deps.serve_cdp)(cfg, Reach { private: opts.allow_private, hosts: opts.allow_hosts }) {
        Ok(()) => EXIT_OK,
        Err(e) => {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            EXIT_FAILED
        }
    }
}

fn run_open(
    url: &str,
    opts: &OpenOptions,
    deps: &Deps<'_>,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    let (lanes, source) = match lanes_cfg::load_lanes(opts.lanes_file.as_deref()) {
        Ok(x) => x,
        Err(e) => {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_USAGE;
        }
    };
    let want = lanes_cfg::infer_want(opts.want, opts.output.as_deref());
    let job = Job {
        url: url.to_string(),
        want,
        must_contain: opts.must_contain.clone(),
        timeout_ms: opts.timeout_ms,
    };

    let outcome = match (deps.run_lanes)(&job, &lanes) {
        Ok(o) => o,
        Err(e) => {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    };

    let _ = writeln!(
        stderr,
        "{}\nLanes config: {source}",
        lanes_cfg::format_outcome_summary(&outcome)
    );

    if outcome.ok {
        if let Some(path) = opts.output.as_deref() {
            if let Err(e) = output::write_bytes(Some(path), &outcome.body, stdout) {
                let _ = writeln!(stderr, "{}", output::format_error(&e));
                return EXIT_FAILED;
            }
        }
    }

    if opts.json {
        let mut obj = serde_json::Map::new();
        obj.insert("ok".into(), json!(outcome.ok));
        obj.insert("url".into(), json!(url));
        obj.insert("want".into(), json!(want));
        obj.insert("lane".into(), json!(outcome.lane));
        obj.insert("attempts".into(), json!(outcome.attempts));
        obj.insert("lanes_source".into(), json!(source));
        if let Some(p) = opts.output.as_deref() {
            obj.insert("output_file".into(), json!(p.to_string_lossy()));
        } else if outcome.ok {
            if want == Want::Screenshot {
                obj.insert(
                    "content_base64".into(),
                    json!(output::base64_encode(&outcome.body)),
                );
                obj.insert("content_type".into(), json!("image/png"));
            } else {
                obj.insert(
                    "content".into(),
                    json!(String::from_utf8_lossy(&outcome.body)),
                );
            }
        }
        let text = serde_json::to_string_pretty(&JsonValue::Object(obj))
            .unwrap_or_else(|_| "{}".into());
        if let Err(e) = output::write_text_stdout(&text, stdout) {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    } else if outcome.ok && opts.output.is_none() {
        if let Err(e) = output::write_bytes(None, &outcome.body, stdout) {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    }

    if outcome.ok {
        EXIT_OK
    } else {
        let _ = writeln!(
            stderr,
            "Error: No lane returned a usable result for {url}.\nNext step: Check `anvil doctor` or pass a lanes config with `--lanes FILE`."
        );
        EXIT_FAILED
    }
}

fn run_page(
    kind: PageCmd,
    url: &str,
    expr: Option<&str>,
    opts: &PageOptions,
    deps: &Deps<'_>,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    let total_start = Instant::now();
    let policy = sandbox_policy_for_page(url, opts.output.as_deref());
    if let Err(code) = enter_and_warn(&policy, deps.enter_sandbox, stderr) {
        return code;
    }

    let mut page = match (deps.make_page)(opts, kind) {
        Ok(p) => p,
        Err(e) => {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    };

    let load_start = Instant::now();
    let report = match page.goto(url, opts.wait, opts.timeout_ms) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    };
    let load_ms = load_start.elapsed().as_millis() as u64;
    let title = page.title();
    let base_url = if report.url.is_empty() {
        url.to_string()
    } else {
        report.url.clone()
    };

    let extract_start = Instant::now();
    let exit_code = match kind {
        PageCmd::Html => {
            let html = page.html();
            let timings = Timings {
                load_ms,
                extract_ms: extract_start.elapsed().as_millis() as u64,
                total_ms: total_start.elapsed().as_millis() as u64,
            };
            emit_text_result(&report, &title, timings, opts, &html, stdout, stderr)
        }
        PageCmd::Text | PageCmd::Markdown | PageCmd::Snapshot | PageCmd::Links | PageCmd::Tables => {
            use anvil_types::{Error, ErrorKind, Reading};
            let reading = match kind {
                PageCmd::Text => Reading::Text,
                PageCmd::Markdown => Reading::Markdown,
                PageCmd::Snapshot => Reading::Snapshot,
                PageCmd::Links => Reading::Links,
                PageCmd::Tables => Reading::Tables,
                _ => unreachable!(),
            };
            let result = match page.read(reading, opts.main_only) {
                Ok(s) if matches!(kind, PageCmd::Links | PageCmd::Tables) =>
                    serde_json::from_str(&s).map(Extracted::Json).map_err(|e| Error::new(ErrorKind::Parse, e.to_string())),
                Ok(s) => Ok(Extracted::Text(s)),
                // Adapters with no live DOM can still supply serialized markup.
                Err(e) if e.kind == ErrorKind::Unsupported =>
                    (deps.extract)(kind, &page.html(), &base_url, opts.viewport, opts.main_only),
                Err(e) => Err(e),
            };
            let timings = Timings {
                load_ms,
                extract_ms: extract_start.elapsed().as_millis() as u64,
                total_ms: total_start.elapsed().as_millis() as u64,
            };
            match result {
                Ok(Extracted::Text(text)) => emit_text_result(&report, &title, timings, opts, &text, stdout, stderr),
                Ok(Extracted::Json(val)) => emit_json_data_result(&report, &title, timings, opts, &val, stdout, stderr),
                Err(e) => {
                    let _ = writeln!(stderr, "{}", output::format_error(&e));
                    return EXIT_FAILED;
                }
            }
        }
        PageCmd::Screenshot => {
            let png = match page.screenshot_png(opts.full_page) {
                Ok(b) => b,
                Err(e) => {
                    let _ = writeln!(stderr, "{}", output::format_error(&e));
                    return EXIT_FAILED;
                }
            };
            let timings = Timings {
                load_ms,
                extract_ms: extract_start.elapsed().as_millis() as u64,
                total_ms: total_start.elapsed().as_millis() as u64,
            };
            emit_png_result(&report, &title, timings, opts, &png, stdout, stderr)
        }
        PageCmd::Eval => {
            let source = expr.unwrap_or("");
            let value = match page.eval(source) {
                Ok(v) => v,
                Err(e) => {
                    let _ = writeln!(stderr, "{}", output::format_error(&e));
                    return EXIT_FAILED;
                }
            };
            let timings = Timings {
                load_ms,
                extract_ms: extract_start.elapsed().as_millis() as u64,
                total_ms: total_start.elapsed().as_millis() as u64,
            };
            if opts.json {
                let data = output::value_to_json(&value);
                emit_json_data_result(&report, &title, timings, opts, &data, stdout, stderr)
            } else {
                let text = output::value_to_plain(&value);
                emit_text_result(&report, &title, timings, opts, &text, stdout, stderr)
            }
        }
    };

    if exit_code != EXIT_OK {
        return exit_code;
    }
    if let Some(msg) = output::incomplete_summary(&report) {
        let _ = writeln!(stderr, "{msg}");
    }
    output::exit_code_for_report(&report)
}

fn emit_text_result(
    report: &anvil_types::LoadReport,
    title: &str,
    timings: Timings,
    opts: &PageOptions,
    text: &str,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    if let Some(path) = opts.output.as_deref() {
        if let Err(e) = output::write_bytes(Some(path), text.as_bytes(), stdout) {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    }
    if opts.json {
        let json_val = output::build_report_json(
            report,
            title,
            timings,
            opts.output.as_deref(),
            ReportPayload::Text(text),
        );
        let rendered = serde_json::to_string_pretty(&json_val).unwrap_or_else(|_| "{}".into());
        if let Err(e) = output::write_text_stdout(&rendered, stdout) {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    } else if opts.output.is_none() {
        if let Err(e) = output::write_text_stdout(text, stdout) {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    }
    EXIT_OK
}

fn emit_json_data_result(
    report: &anvil_types::LoadReport,
    title: &str,
    timings: Timings,
    opts: &PageOptions,
    data: &JsonValue,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    let rendered_data = serde_json::to_string_pretty(data).unwrap_or_else(|_| "null".into());
    if let Some(path) = opts.output.as_deref() {
        if let Err(e) = output::write_bytes(Some(path), rendered_data.as_bytes(), stdout) {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    }
    if opts.json {
        let json_val = output::build_report_json(
            report,
            title,
            timings,
            opts.output.as_deref(),
            ReportPayload::Data(data),
        );
        let rendered = serde_json::to_string_pretty(&json_val).unwrap_or_else(|_| "{}".into());
        if let Err(e) = output::write_text_stdout(&rendered, stdout) {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    } else if opts.output.is_none() {
        if let Err(e) = output::write_text_stdout(&rendered_data, stdout) {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    }
    EXIT_OK
}

fn emit_png_result(
    report: &anvil_types::LoadReport,
    title: &str,
    timings: Timings,
    opts: &PageOptions,
    png: &[u8],
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    if let Some(path) = opts.output.as_deref() {
        if let Err(e) = output::write_bytes(Some(path), png, stdout) {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    }
    if opts.json {
        let json_val = output::build_report_json(
            report,
            title,
            timings,
            opts.output.as_deref(),
            ReportPayload::Png(png),
        );
        let rendered = serde_json::to_string_pretty(&json_val).unwrap_or_else(|_| "{}".into());
        if let Err(e) = output::write_text_stdout(&rendered, stdout) {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    } else if opts.output.is_none() {
        if let Err(e) = output::write_bytes(None, png, stdout) {
            let _ = writeln!(stderr, "{}", output::format_error(&e));
            return EXIT_FAILED;
        }
    }
    EXIT_OK
}
