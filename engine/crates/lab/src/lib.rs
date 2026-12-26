//! Local test pages, a fixture server, and comparisons against Chrome and other engines.

pub mod base64;
pub mod cdp;
pub mod image_diff;
pub mod report;
pub mod runner;
pub mod server;
pub mod sha1;
pub mod text_diff;

pub use image_diff::{compare_images, CompareConfig, ImageComparison, ImageMetrics, RgbaImage};
pub use report::{render_html, write_reports, LabReport, LabSummary, PageReport};
pub use runner::{run_lab, RunConfig, MAX_CONCURRENCY};
pub use server::FixtureServer;
pub use text_diff::{compare_text, normalize_whitespace, TextComparison};
