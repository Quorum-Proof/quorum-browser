//! JSON and single-file self-contained HTML report writer.

use crate::base64;
use crate::image_diff::ImageMetrics;
use crate::text_diff::TextComparison;
use anvil_types::{Error, ErrorKind, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LabSummary {
    pub total_pages: usize,
    pub compared_pages: usize,
    pub error_pages: usize,
    pub avg_pixel_match_pct: f64,
    pub min_pixel_match_pct: f64,
    pub avg_structural_score_pct: f64,
    pub min_structural_score_pct: f64,
    pub avg_text_match_pct: f64,
    pub text_compared_pages: usize,
    pub min_text_match_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageReport {
    pub page: String,
    pub ref_url: String,
    pub sut_url: String,
    pub status: String, // "ok" | "error"
    pub error: Option<String>,
    pub elapsed_ms: u64,
    pub image: Option<ImageMetrics>,
    pub text: Option<TextComparison>,
    #[serde(skip_serializing)]
    pub ref_png: Option<Vec<u8>>,
    #[serde(skip_serializing)]
    pub sut_png: Option<Vec<u8>>,
    #[serde(skip_serializing)]
    pub diff_png: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LabReport {
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub channel_tol: u8,
    pub shift_radius: i32,
    pub concurrency: usize,
    pub sut_cmd: String,
    pub ref_pages_dir: String,
    pub sut_pages_dir: String,
    pub summary: LabSummary,
    pub pages: Vec<PageReport>,
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn badge_class(pct: f64) -> &'static str {
    if pct >= 99.0 {
        "good"
    } else if pct >= 90.0 {
        "warn"
    } else {
        "bad"
    }
}

pub fn render_html(report: &LabReport) -> String {
    let s = &report.summary;
    let mut html = String::with_capacity(64 * 1024);
    html.push_str(&format!(
r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Anvil Lab Visual Report</title>
<style>
body{{margin:0;padding:24px;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Liberation Sans,sans-serif;background:#0f172a;color:#e2e8f0}}
h1{{margin:0 0 6px;font-size:24px}}
.meta{{color:#94a3b8;font-size:13px;margin-bottom:20px}}
.kpis{{display:grid;grid-template-columns:repeat(auto-fit,minmax(170px,1fr));gap:12px;margin-bottom:20px}}
.kpi{{background:#1e293b;border:1px solid #334155;border-radius:8px;padding:14px}}
.kpi .lbl{{font-size:12px;color:#94a3b8;text-transform:uppercase;letter-spacing:.04em}}
.kpi .val{{font-size:24px;font-weight:700;margin-top:4px}}
.legend{{font-size:12px;color:#cbd5e1;margin-bottom:16px;display:flex;gap:14px;flex-wrap:wrap;align-items:center}}
.dot{{display:inline-block;width:11px;height:11px;border-radius:2px;margin-right:4px;vertical-align:middle}}
.controls{{display:flex;gap:10px;margin-bottom:16px;flex-wrap:wrap}}
.controls button{{background:#1e293b;color:#e2e8f0;border:1px solid #475569;padding:6px 12px;border-radius:6px;cursor:pointer;font-size:13px}}
.controls button.active{{background:#0f766e;border-color:#14b8a6}}
.card{{background:#1e293b;border:1px solid #334155;border-radius:10px;padding:16px;margin-bottom:18px}}
.card-head{{display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:10px;margin-bottom:12px}}
.card-title{{font-size:16px;font-weight:700;font-family:ui-monospace,monospace}}
.badges{{display:flex;gap:8px;flex-wrap:wrap;font-size:12px;font-weight:700}}
.b{{padding:4px 9px;border-radius:999px}}
.good{{background:#064e3b;color:#6ee7b7}}
.warn{{background:#78350f;color:#fcd34d}}
.bad{{background:#7f1d1d;color:#fca5a5}}
.muted{{background:#334155;color:#cbd5e1}}
.imgs{{display:grid;grid-template-columns:repeat(3,1fr);gap:10px}}
.pane{{background:#0f172a;border:1px solid #334155;border-radius:6px;overflow:hidden}}
.pane figcaption{{font-size:11px;color:#94a3b8;padding:5px 8px;border-bottom:1px solid #334155}}
.pane img{{display:block;width:100%;height:auto;background:#fff}}
.err{{background:#450a0a;border:1px solid #dc2626;color:#fecaca;padding:12px;border-radius:6px;font-family:monospace;font-size:13px}}
.txt-diff{{margin-top:10px;display:grid;grid-template-columns:1fr 1fr;gap:10px;font-size:12px}}
.txt-diff pre{{margin:0;background:#0f172a;border:1px solid #334155;padding:8px;border-radius:6px;white-space:pre-wrap;word-break:break-word;max-height:110px;overflow:auto}}
</style></head><body>
<h1>Anvil Lab Visual Report</h1>
<div class="meta">Viewport {w}x{h} | tol={tol} | shift_radius={rad}px | concurrency={conc} | SUT: <code>{sut}</code></div>
<div class="kpis">
  <div class="kpi"><div class="lbl">Pages</div><div class="val">{compared}/{total}</div></div>
  <div class="kpi"><div class="lbl">Avg Pixel Match</div><div class="val">{avg_px:.2}%</div></div>
  <div class="kpi"><div class="lbl">Avg Structural</div><div class="val">{avg_st:.2}%</div></div>
  <div class="kpi"><div class="lbl">Avg Text Match</div><div class="val">{avg_tx}</div></div>
  <div class="kpi"><div class="lbl">Errors</div><div class="val">{errs}</div></div>
</div>
<div class="legend">
  <span>Diff legend:</span>
  <span><i class="dot" style="background:#d4d4d8"></i>Exact</span>
  <span><i class="dot" style="background:#f5be3c"></i>Within tolerance</span>
  <span><i class="dot" style="background:#38bdf8"></i>Shifted (forgiven in structural)</span>
  <span><i class="dot" style="background:#e11d6e"></i>Mismatch</span>
</div>
<div class="controls">
  <button class="active" onclick="filt('all',this)">All ({total})</button>
  <button onclick="filt('changed',this)">Below 99% pixel</button>
  <button onclick="filt('errors',this)">Errors ({errs})</button>
</div>
<div id="cards">
"#,
        w = report.viewport_width,
        h = report.viewport_height,
        tol = report.channel_tol,
        rad = report.shift_radius,
        conc = report.concurrency,
        sut = escape_html(&report.sut_cmd),
        compared = s.compared_pages,
        total = s.total_pages,
        avg_px = s.avg_pixel_match_pct,
        avg_st = s.avg_structural_score_pct,
        avg_tx = if s.text_compared_pages > 0 {
            format!("{:.2}%", s.avg_text_match_pct)
        } else {
            "n/a".to_string()
        },
        errs = s.error_pages,
    ));

    for p in &report.pages {
        let px_pct = p.image.as_ref().map(|i| i.pixel_match_pct).unwrap_or(-1.0);
        let changed = p.status == "error" || px_pct < 99.0;
        html.push_str(&format!(
            "<section class=\"card\" data-status=\"{}\" data-changed=\"{}\"><div class=\"card-head\"><div class=\"card-title\">{}</div><div class=\"badges\">",
            escape_html(&p.status),
            if changed { "1" } else { "0" },
            escape_html(&p.page)
        ));
        if let Some(ref im) = p.image {
            html.push_str(&format!(
                "<span class=\"b {}\">Pixel {:.2}%</span><span class=\"b {}\">Struct {:.2}%</span><span class=\"b muted\">SSIM {:.2}% / Shift {:.2}%</span>",
                badge_class(im.pixel_match_pct),
                im.pixel_match_pct,
                badge_class(im.structural_score_pct),
                im.structural_score_pct,
                im.block_ssim_pct,
                im.shift_match_pct,
            ));
        }
        if let Some(ref tx) = p.text {
            if tx.provided {
                html.push_str(&format!(
                    "<span class=\"b {}\">Text {:.2}%</span>",
                    badge_class(tx.similarity_pct),
                    tx.similarity_pct
                ));
            } else {
                html.push_str("<span class=\"b muted\">Text n/a</span>");
            }
        }
        html.push_str(&format!(
            "<span class=\"b muted\">{} ms</span></div></div>",
            p.elapsed_ms
        ));

        if let Some(ref err) = p.error {
            html.push_str(&format!("<div class=\"err\">{}</div>", escape_html(err)));
        } else {
            html.push_str("<div class=\"imgs\">");
            for (label, bytes_opt) in [
                ("Reference (Chrome)", &p.ref_png),
                ("Under Test", &p.sut_png),
                ("Difference", &p.diff_png),
            ] {
                html.push_str(&format!("<figure class=\"pane\" style=\"margin:0\"><figcaption>{label}</figcaption>"));
                if let Some(bytes) = bytes_opt {
                    html.push_str(&format!(
                        "<img loading=\"lazy\" src=\"data:image/png;base64,{}\" alt=\"{label}\">",
                        base64::encode(bytes)
                    ));
                }
                html.push_str("</figure>");
            }
            html.push_str("</div>");
            if let Some(ref tx) = p.text {
                if tx.provided && !tx.exact_match {
                    html.push_str(&format!(
                        "<div class=\"txt-diff\"><pre><strong>Ref ({} chars):</strong>\n{}</pre><pre><strong>SUT ({} chars):</strong>\n{}</pre></div>",
                        tx.ref_chars,
                        escape_html(&tx.ref_preview),
                        tx.sut_chars,
                        escape_html(&tx.sut_preview)
                    ));
                }
            }
        }
        html.push_str("</section>\n");
    }

    html.push_str(
r#"</div>
<script>
function filt(mode, btn) {
  document.querySelectorAll('.controls button').forEach(b => b.classList.remove('active'));
  btn.classList.add('active');
  document.querySelectorAll('#cards .card').forEach(c => {
    const show = mode === 'all' || (mode === 'changed' && c.dataset.changed === '1') || (mode === 'errors' && c.dataset.status === 'error');
    c.style.display = show ? '' : 'none';
  });
}
</script></body></html>"#
    );
    html
}

pub fn write_reports(report: &LabReport, out_dir: &Path, save_pngs: bool) -> Result<()> {
    std::fs::create_dir_all(out_dir)
        .map_err(|e| Error::new(ErrorKind::Io, format!("create out dir: {e}")))?;

    let json = serde_json::to_string_pretty(report)
        .map_err(|e| Error::new(ErrorKind::Io, format!("serialize report json: {e}")))?;
    std::fs::write(out_dir.join("report.json"), json)
        .map_err(|e| Error::new(ErrorKind::Io, format!("write report.json: {e}")))?;

    let html = render_html(report);
    std::fs::write(out_dir.join("report.html"), html)
        .map_err(|e| Error::new(ErrorKind::Io, format!("write report.html: {e}")))?;

    if save_pngs {
        let png_dir = out_dir.join("png");
        std::fs::create_dir_all(&png_dir)
            .map_err(|e| Error::new(ErrorKind::Io, format!("create png dir: {e}")))?;
        for p in &report.pages {
            let stem = p.page.trim_end_matches(".html");
            if let Some(ref b) = p.ref_png {
                std::fs::write(png_dir.join(format!("{stem}.ref.png")), b)
                    .map_err(|e| Error::new(ErrorKind::Io, format!("write ref png: {e}")))?;
            }
            if let Some(ref b) = p.sut_png {
                std::fs::write(png_dir.join(format!("{stem}.sut.png")), b)
                    .map_err(|e| Error::new(ErrorKind::Io, format!("write sut png: {e}")))?;
            }
            if let Some(ref b) = p.diff_png {
                std::fs::write(png_dir.join(format!("{stem}.diff.png")), b)
                    .map_err(|e| Error::new(ErrorKind::Io, format!("write diff png: {e}")))?;
            }
        }
    }
    Ok(())
}
