//! Parallel lab runner (max 4 pages concurrently) driving Chrome reference and SUT command template.

use crate::cdp::{self, CaptureResult, ChromeOptions, TempProfile};
use crate::image_diff::{compare_images, CompareConfig, RgbaImage};
use crate::report::{LabReport, LabSummary, PageReport};
use crate::server::FixtureServer;
use crate::text_diff::compare_text;
use anvil_types::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const MAX_CONCURRENCY: usize = 4;

#[derive(Debug, Clone)]
pub struct RunConfig {
    pub pages_dir: PathBuf,
    pub sut_pages_dir: Option<PathBuf>,
    pub out_dir: PathBuf,
    pub sut_cmd: String,
    pub chrome_bin: String,
    pub width: u32,
    pub height: u32,
    pub concurrency: usize,
    pub channel_tol: u8,
    pub shift_radius: i32,
    pub timeout_ms: u64,
    pub settle_ms: u64,
    pub save_pngs: bool,
    pub filter: Option<String>,
    pub limit: Option<usize>,
}

/// POSIX-style argv tokenizer so command templates execute without shell injection.
pub fn split_command_template(input: &str) -> Result<Vec<String>> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut chars = input.chars().peekable();
    let mut quote: Option<char> = None;

    while let Some(ch) = chars.next() {
        match quote {
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            Some('"') => {
                if ch == '"' {
                    quote = None;
                } else if ch == '\\' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                } else {
                    cur.push(ch);
                }
            }
            None => match ch {
                '\'' | '"' => {
                    in_token = true;
                    quote = Some(ch);
                }
                '\\' => {
                    in_token = true;
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                }
                c if c.is_whitespace() => {
                    if in_token {
                        args.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                }
                _ => {
                    in_token = true;
                    cur.push(ch);
                }
            },
            _ => unreachable!(),
        }
    }
    if quote.is_some() {
        return Err(Error::new(ErrorKind::Parse, "unclosed quote in --sut-cmd"));
    }
    if in_token {
        args.push(cur);
    }
    if args.is_empty() {
        return Err(Error::new(ErrorKind::Parse, "empty --sut-cmd"));
    }
    Ok(args)
}

fn check_no_port_9222(cmd: &str) -> Result<()> {
    if cmd.contains("9222") {
        return Err(Error::new(
            ErrorKind::Blocked,
            "refusing command template mentioning forbidden port 9222",
        ));
    }
    Ok(())
}

fn run_sut_template(
    template: &str,
    url: &str,
    width: u32,
    height: u32,
    timeout_ms: u64,
) -> Result<(Vec<u8>, Option<String>)> {
    check_no_port_9222(template)?;
    let work = TempProfile::new("anvil-lab-sut")?;
    let out_png = work.path().join("shot.png");
    let out_text = work.path().join("text.txt");
    let profile_dir = work.path().join("profile");
    std::fs::create_dir_all(&profile_dir)
        .map_err(|e| Error::new(ErrorKind::Io, format!("create sut profile dir: {e}")))?;

    let wants_text = template.contains("{text}");
    let tokens = split_command_template(template)?;
    let expanded: Vec<String> = tokens
        .into_iter()
        .map(|tok| {
            tok.replace("{url}", url)
                .replace("{out}", &out_png.to_string_lossy())
                .replace("{text}", &out_text.to_string_lossy())
                .replace("{width}", &width.to_string())
                .replace("{height}", &height.to_string())
                .replace("{profile}", &profile_dir.to_string_lossy())
        })
        .collect();

    let mut cmd = Command::new(&expanded[0]);
    cmd.args(&expanded[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| Error::new(ErrorKind::Io, format!("spawn sut '{}': {e}", expanded[0])))?;

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::new(ErrorKind::Timeout, "sut command timed out"));
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::new(ErrorKind::Io, format!("wait sut: {e}")));
            }
        }
    };
    let output = child
        .wait_with_output()
        .map_err(|e| Error::new(ErrorKind::Io, format!("read sut output: {e}")))?;
    if !status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(Error::new(
            ErrorKind::Other,
            format!("sut exited with {status}: {}", stderr.trim()),
        ));
    }

    let png = std::fs::read(&out_png).map_err(|e| {
        Error::new(
            ErrorKind::Io,
            format!("sut did not write screenshot at {}: {e}", out_png.display()),
        )
    })?;
    let text = if wants_text {
        Some(std::fs::read_to_string(&out_text).map_err(|e| {
            Error::new(
                ErrorKind::Io,
                format!("sut did not write text file at {}: {e}", out_text.display()),
            )
        })?)
    } else {
        None
    };
    Ok((png, text))
}

fn discover_pages(dir: &Path, filter: Option<&str>, limit: Option<usize>) -> Result<Vec<String>> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| Error::new(ErrorKind::Io, format!("read pages dir '{}': {e}", dir.display())))?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file())
        .filter(|e| {
            e.path()
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| x.eq_ignore_ascii_case("html"))
                .unwrap_or(false)
        })
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| filter.map(|f| n.contains(f)).unwrap_or(true))
        .collect();
    names.sort();
    if let Some(lim) = limit {
        names.truncate(lim);
    }
    if names.is_empty() {
        return Err(Error::new(
            ErrorKind::NotFound,
            format!("no .html test pages found in '{}'", dir.display()),
        ));
    }
    Ok(names)
}

fn run_one_page(
    page_name: &str,
    ref_base: &str,
    sut_base: &str,
    cfg: &RunConfig,
) -> PageReport {
    let started = Instant::now();
    let ref_url = format!("{ref_base}/{page_name}");
    let sut_url = format!("{sut_base}/{page_name}");
    let chrome_opts = ChromeOptions {
        binary: cfg.chrome_bin.clone(),
        width: cfg.width,
        height: cfg.height,
        timeout_ms: cfg.timeout_ms,
        settle_ms: cfg.settle_ms,
    };

    let ref_cap: CaptureResult = match cdp::capture_page(&ref_url, &chrome_opts) {
        Ok(c) => c,
        Err(e) => {
            return PageReport {
                page: page_name.to_string(),
                ref_url,
                sut_url,
                status: "error".into(),
                error: Some(format!("reference Chrome failed: {e}")),
                elapsed_ms: started.elapsed().as_millis() as u64,
                image: None,
                text: None,
                ref_png: None,
                sut_png: None,
                diff_png: None,
            };
        }
    };

    let sut_res = if cfg.sut_cmd == "chrome-cdp" {
        cdp::capture_page(&sut_url, &chrome_opts).map(|c| (c.png, Some(c.visible_text)))
    } else {
        run_sut_template(&cfg.sut_cmd, &sut_url, cfg.width, cfg.height, cfg.timeout_ms)
    };
    let (sut_png, sut_text) = match sut_res {
        Ok(pair) => pair,
        Err(e) => {
            return PageReport {
                page: page_name.to_string(),
                ref_url,
                sut_url,
                status: "error".into(),
                error: Some(format!("SUT failed: {e}")),
                elapsed_ms: started.elapsed().as_millis() as u64,
                image: None,
                text: None,
                ref_png: Some(ref_cap.png),
                sut_png: None,
                diff_png: None,
            };
        }
    };

    let ref_img = match RgbaImage::decode_png(&ref_cap.png) {
        Ok(i) => i,
        Err(e) => {
            return PageReport {
                page: page_name.to_string(),
                ref_url,
                sut_url,
                status: "error".into(),
                error: Some(format!("decode reference PNG: {e}")),
                elapsed_ms: started.elapsed().as_millis() as u64,
                image: None,
                text: None,
                ref_png: None,
                sut_png: None,
                diff_png: None,
            };
        }
    };
    let sut_img = match RgbaImage::decode_png(&sut_png) {
        Ok(i) => i,
        Err(e) => {
            return PageReport {
                page: page_name.to_string(),
                ref_url,
                sut_url,
                status: "error".into(),
                error: Some(format!("decode SUT PNG: {e}")),
                elapsed_ms: started.elapsed().as_millis() as u64,
                image: None,
                text: None,
                ref_png: None,
                sut_png: None,
                diff_png: None,
            };
        }
    };

    let cmp = match compare_images(
        &ref_img,
        &sut_img,
        CompareConfig {
            channel_tol: cfg.channel_tol,
            shift_radius: cfg.shift_radius,
        },
    ) {
        Ok(c) => c,
        Err(e) => {
            return PageReport {
                page: page_name.to_string(),
                ref_url,
                sut_url,
                status: "error".into(),
                error: Some(format!("compare images: {e}")),
                elapsed_ms: started.elapsed().as_millis() as u64,
                image: None,
                text: None,
                ref_png: None,
                sut_png: None,
                diff_png: None,
            };
        }
    };

    let text_cmp = compare_text(&ref_cap.visible_text, sut_text.as_deref());
    PageReport {
        page: page_name.to_string(),
        ref_url,
        sut_url,
        status: "ok".into(),
        error: None,
        elapsed_ms: started.elapsed().as_millis() as u64,
        image: Some(cmp.metrics),
        text: Some(text_cmp),
        ref_png: Some(ref_cap.png),
        sut_png: Some(sut_png),
        diff_png: Some(cmp.diff_png),
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub fn run_lab(cfg: &RunConfig) -> Result<LabReport> {
    if cfg.sut_cmd != "chrome-cdp" {
        check_no_port_9222(&cfg.sut_cmd)?;
        let _ = split_command_template(&cfg.sut_cmd)?;
    }
    let concurrency = cfg.concurrency.clamp(1, MAX_CONCURRENCY);
    let pages = discover_pages(&cfg.pages_dir, cfg.filter.as_deref(), cfg.limit)?;
    let sut_dir = cfg.sut_pages_dir.as_deref().unwrap_or(&cfg.pages_dir);

    let ref_server = FixtureServer::start(&cfg.pages_dir)?;
    let sut_server = if cfg.sut_pages_dir.is_some() {
        Some(FixtureServer::start(sut_dir)?)
    } else {
        None
    };
    let ref_base = ref_server.base_url();
    let sut_base = sut_server
        .as_ref()
        .map(|s| s.base_url())
        .unwrap_or_else(|| ref_base.clone());

    let queue = Arc::new(Mutex::new(pages.clone()));
    let results = Arc::new(Mutex::new(Vec::<PageReport>::with_capacity(pages.len())));
    let workers = concurrency.min(pages.len());
    let mut handles = Vec::with_capacity(workers);

    for _ in 0..workers {
        let q = Arc::clone(&queue);
        let res = Arc::clone(&results);
        let cfg_clone = cfg.clone();
        let rb = ref_base.clone();
        let sb = sut_base.clone();
        handles.push(thread::spawn(move || loop {
            let next = {
                let mut guard = q.lock().unwrap();
                if guard.is_empty() {
                    None
                } else {
                    Some(guard.remove(0))
                }
            };
            let Some(name) = next else { break };
            let r = run_one_page(&name, &rb, &sb, &cfg_clone);
            eprintln!(
                "[{}] {} {}",
                r.status,
                r.page,
                r.image
                    .as_ref()
                    .map(|i| format!("pixel={:.2}% struct={:.2}%", i.pixel_match_pct, i.structural_score_pct))
                    .unwrap_or_else(|| r.error.clone().unwrap_or_default())
            );
            res.lock().unwrap().push(r);
        }));
    }
    for h in handles {
        let _ = h.join();
    }

    let mut page_reports = Arc::try_unwrap(results).unwrap().into_inner().unwrap();
    page_reports.sort_by(|a, b| a.page.cmp(&b.page));

    let mut compared = 0usize;
    let mut errors = 0usize;
    let mut sum_px = 0.0;
    let mut min_px = 100.0;
    let mut sum_st = 0.0;
    let mut min_st = 100.0;
    let mut text_compared = 0usize;
    let mut sum_tx = 0.0;
    let mut min_tx = 100.0;

    for r in &page_reports {
        if let Some(ref im) = r.image {
            compared += 1;
            sum_px += im.pixel_match_pct;
            min_px = f64::min(min_px, im.pixel_match_pct);
            sum_st += im.structural_score_pct;
            min_st = f64::min(min_st, im.structural_score_pct);
        } else {
            errors += 1;
        }
        if let Some(ref tx) = r.text {
            if tx.provided {
                text_compared += 1;
                sum_tx += tx.similarity_pct;
                min_tx = f64::min(min_tx, tx.similarity_pct);
            }
        }
    }

    let summary = LabSummary {
        total_pages: page_reports.len(),
        compared_pages: compared,
        error_pages: errors,
        avg_pixel_match_pct: if compared > 0 { round2(sum_px / compared as f64) } else { 0.0 },
        min_pixel_match_pct: if compared > 0 { min_px } else { 0.0 },
        avg_structural_score_pct: if compared > 0 { round2(sum_st / compared as f64) } else { 0.0 },
        min_structural_score_pct: if compared > 0 { min_st } else { 0.0 },
        avg_text_match_pct: if text_compared > 0 { round2(sum_tx / text_compared as f64) } else { 0.0 },
        text_compared_pages: text_compared,
        min_text_match_pct: if text_compared > 0 { min_tx } else { 0.0 },
    };

    let report = LabReport {
        viewport_width: cfg.width,
        viewport_height: cfg.height,
        channel_tol: cfg.channel_tol,
        shift_radius: cfg.shift_radius,
        concurrency,
        sut_cmd: cfg.sut_cmd.clone(),
        ref_pages_dir: cfg.pages_dir.display().to_string(),
        sut_pages_dir: sut_dir.display().to_string(),
        summary,
        pages: page_reports,
    };
    crate::report::write_reports(&report, &cfg.out_dir, cfg.save_pngs)?;
    Ok(report)
}
