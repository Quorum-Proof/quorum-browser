//! Serves the DevTools protocol over fake pages (Node + jsdom), for driving with real
//! Playwright and Puppeteer. Prints `READY http://127.0.0.1:<port>` once listening.
//!   cargo run -p anvil-cdp --example fake_server -- [port] [token]
#[path = "../tests/support/mod.rs"]
mod support;

fn main() {
    let mut args = std::env::args().skip(1);
    let port: u16 = args.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let token = args.next().filter(|t| !t.is_empty());
    if !support::node_available() {
        eprintln!("fake_server needs node and jsdom (set ANVIL_NODE_MODULES)");
        std::process::exit(2);
    }
    let server = match anvil_cdp::CdpServer::bind(anvil_cdp::CdpConfig { port, token, ..Default::default() }, support::node_factory()) {
        Ok(s) => s,
        Err(e) => { eprintln!("{e}"); std::process::exit(1); }
    };
    println!("READY http://127.0.0.1:{} {}", server.local_addr().port(), server.browser_ws_url());
    use std::io::Write;
    let _ = std::io::stdout().flush();
    if let Err(e) = server.run() { eprintln!("{e}"); std::process::exit(1); }
}
