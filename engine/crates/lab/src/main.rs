//! `anvil-lab` CLI: visual comparison judge and standalone local fixture server.

use anvil_lab::cdp::find_chrome_binary;
use anvil_lab::runner::{run_lab, RunConfig, MAX_CONCURRENCY};
use anvil_lab::server::FixtureServer;
use std::path::PathBuf;
use std::process::ExitCode;

fn print_usage() {
    eprintln!(
        "Usage:
  anvil-lab [run] --pages <dir> --sut-cmd <cmd-template|chrome-cdp> --out <dir> [options]
  anvil-lab serve --pages <dir> [--port 0]

Options for run:
  --pages <dir>          Reference test pages directory (default: crates/lab/pages)
  --sut-pages <dir>      Optional alternate pages directory served to browser under test
  --sut-cmd <template>   Command template with {{url}}, {{out}}, optional {{text}}, {{width}}, {{height}}, {{profile}}
                         Use 'chrome-cdp' to compare Chrome against itself (or --sut-pages)
  --out <dir>            Output directory for report.json and report.html (default: lab-out)
  --chrome-bin <path>    Chrome binary path (default: auto-detected google-chrome)
  --width <px>           Viewport width (default: 1280)
  --height <px>          Viewport height (default: 720)
  --jobs <1..=4>         Max concurrent pages (default: 4, hard max: 4)
  --channel-tol <0..255> Per-channel pixel tolerance (default: 8)
  --shift-radius <0..6>  Shift forgiveness radius for structural score (default: 2)
  --timeout-ms <ms>      Per-page timeout (default: 30000)
  --settle-ms <ms>       Post-load settle delay (default: 250)
  --filter <substr>      Only run pages whose filename contains substr
  --limit <N>            Run at most N pages
  --save-pngs            Also save individual ref/sut/diff PNGs under <out>/png/
"
    );
}

fn next_val(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("missing value for {flag}"))
}

fn run_serve(args: &[String]) -> Result<(), String> {
    let mut pages = PathBuf::from("crates/lab/pages");
    let mut port = 0u16;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pages" => pages = PathBuf::from(next_val(args, &mut i, "--pages")?),
            "--port" => {
                port = next_val(args, &mut i, "--port")?
                    .parse::<u16>()
                    .map_err(|_| "invalid --port".to_string())?;
            }
            "--help" | "-h" => {
                print_usage();
                return Ok(());
            }
            other => return Err(format!("unknown flag: {other}")),
        }
        i += 1;
    }
    let srv = FixtureServer::start_on_port(&pages, port).map_err(|e| e.to_string())?;
    println!("{}", srv.base_url());
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

fn run_judge(args: &[String]) -> Result<(), String> {
    let mut cfg = RunConfig {
        pages_dir: PathBuf::from("crates/lab/pages"),
        sut_pages_dir: None,
        out_dir: PathBuf::from("lab-out"),
        sut_cmd: "chrome-cdp".into(),
        chrome_bin: find_chrome_binary(),
        width: 1280,
        height: 720,
        concurrency: MAX_CONCURRENCY,
        channel_tol: 8,
        shift_radius: 2,
        timeout_ms: 30_000,
        settle_ms: 250,
        save_pngs: false,
        filter: None,
        limit: None,
    };

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pages" => cfg.pages_dir = PathBuf::from(next_val(args, &mut i, "--pages")?),
            "--sut-pages" => {
                cfg.sut_pages_dir = Some(PathBuf::from(next_val(args, &mut i, "--sut-pages")?))
            }
            "--out" => cfg.out_dir = PathBuf::from(next_val(args, &mut i, "--out")?),
            "--sut-cmd" => cfg.sut_cmd = next_val(args, &mut i, "--sut-cmd")?,
            "--chrome-bin" => cfg.chrome_bin = next_val(args, &mut i, "--chrome-bin")?,
            "--width" => {
                cfg.width = next_val(args, &mut i, "--width")?
                    .parse()
                    .map_err(|_| "invalid --width".to_string())?;
            }
            "--height" => {
                cfg.height = next_val(args, &mut i, "--height")?
                    .parse()
                    .map_err(|_| "invalid --height".to_string())?;
            }
            "--jobs" => {
                cfg.concurrency = next_val(args, &mut i, "--jobs")?
                    .parse::<usize>()
                    .map_err(|_| "invalid --jobs".to_string())?
                    .clamp(1, MAX_CONCURRENCY);
            }
            "--channel-tol" => {
                cfg.channel_tol = next_val(args, &mut i, "--channel-tol")?
                    .parse()
                    .map_err(|_| "invalid --channel-tol".to_string())?;
            }
            "--shift-radius" => {
                cfg.shift_radius = next_val(args, &mut i, "--shift-radius")?
                    .parse::<i32>()
                    .map_err(|_| "invalid --shift-radius".to_string())?
                    .clamp(0, 6);
            }
            "--timeout-ms" => {
                cfg.timeout_ms = next_val(args, &mut i, "--timeout-ms")?
                    .parse()
                    .map_err(|_| "invalid --timeout-ms".to_string())?;
            }
            "--settle-ms" => {
                cfg.settle_ms = next_val(args, &mut i, "--settle-ms")?
                    .parse()
                    .map_err(|_| "invalid --settle-ms".to_string())?;
            }
            "--filter" => cfg.filter = Some(next_val(args, &mut i, "--filter")?),
            "--limit" => {
                cfg.limit = Some(
                    next_val(args, &mut i, "--limit")?
                        .parse()
                        .map_err(|_| "invalid --limit".to_string())?,
                );
            }
            "--save-pngs" => cfg.save_pngs = true,
            "--help" | "-h" => {
                print_usage();
                return Ok(());
            }
            other => return Err(format!("unknown flag: {other}")),
        }
        i += 1;
    }

    let report = run_lab(&cfg).map_err(|e| e.to_string())?;
    let s = &report.summary;
    println!(
        "SUMMARY pages={}/{} errors={} avg_pixel={:.2}% min_pixel={:.2}% avg_struct={:.2}% min_struct={:.2}% avg_text={:.2}% ({} text) json={} html={}",
        s.compared_pages,
        s.total_pages,
        s.error_pages,
        s.avg_pixel_match_pct,
        s.min_pixel_match_pct,
        s.avg_structural_score_pct,
        s.min_structural_score_pct,
        s.avg_text_match_pct,
        s.text_compared_pages,
        cfg.out_dir.join("report.json").display(),
        cfg.out_dir.join("report.html").display(),
    );
    Ok(())
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let res = match raw.first().map(String::as_str) {
        Some("serve") => run_serve(&raw[1..]),
        Some("run") => run_judge(&raw[1..]),
        Some("--help" | "-h") => {
            print_usage();
            Ok(())
        }
        _ => run_judge(&raw),
    };
    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
