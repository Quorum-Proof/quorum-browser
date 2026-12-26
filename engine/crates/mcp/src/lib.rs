//! MCP server over standard input and output for Claude Code, Codex and Antigravity.
//! Implements MCP specification **2026-07-28** (stateless `server/discover` and per-request
//! `_meta["io.modelcontextprotocol/protocolVersion"]`) with **2025-11-25** `initialize` compatibility.

use anvil_types::*;
use std::io::{BufRead, Write};
use std::sync::Arc;

mod base64;
mod server;
mod tabs;
mod text;
mod tools;
mod extra;
mod refs;

/// Current published MCP specification version implemented by this server.
pub const PROTOCOL_VERSION: &str = "2026-07-28";

/// Protocol versions accepted by this server (newest first).
pub const SUPPORTED_VERSIONS: &[&str] = &[PROTOCOL_VERSION, "2025-11-25"];

/// Default byte cap for `read`, `find`, and `evaluate` responses.
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = tools::DEFAULT_MAX_OUTPUT_BYTES;

/// Hook for converting raw HTML into readable text: `(html, base_url, main_only) -> text`.
/// The lead can pass an adapter around `anvil-extract` via [`serve_stdio_with_extractor`].
pub type HtmlExtractor = Arc<dyn Fn(&str, &str, bool) -> String + Send + Sync>;

/// Built-in visible-text HTML reader used when no custom extractor is supplied.
pub fn default_extractor() -> HtmlExtractor {
    Arc::new(text::html_to_visible_text)
}

/// Serves MCP over stdin/stdout using the built-in visible-text HTML reader.
pub fn serve_stdio(pages: PageFactory) -> Result<()> {
    serve_stdio_with_extractor(pages, default_extractor())
}

/// Serves MCP over stdin/stdout using a caller-supplied HTML extractor (e.g. `anvil-extract`).
pub fn serve_stdio_with_extractor(pages: PageFactory, extractor: HtmlExtractor) -> Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    serve_io_with_extractor(stdin.lock(), stdout, pages, extractor)
}

/// Serves MCP over arbitrary line-buffered input and writable output streams.
pub fn serve_io<R: BufRead, W: Write + Send + 'static>(
    input: R,
    output: W,
    pages: PageFactory,
) -> Result<()> {
    serve_io_with_extractor(input, output, pages, default_extractor())
}

/// Serves MCP over arbitrary streams using a caller-supplied HTML extractor.
pub fn serve_io_with_extractor<R: BufRead, W: Write + Send + 'static>(
    input: R,
    output: W,
    pages: PageFactory,
    extractor: HtmlExtractor,
) -> Result<()> {
    server::serve_io(input, output, pages, extractor)
}
