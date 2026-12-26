//! Chrome DevTools Protocol server, so Playwright and Puppeteer scripts connect unchanged.
//!
//! `chromium.connectOverCDP("http://127.0.0.1:9477")` and
//! `puppeteer.connect({ browserURL: "http://127.0.0.1:9477" })` both work. The server listens
//! on 127.0.0.1 only, refuses requests carrying a browser `Origin` or a foreign `Host`, and
//! can require a token (`?token=` or `Authorization: Bearer`).
use anvil_types::*;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

mod cookies;
mod download;
mod http;
mod hub;
mod page;
mod proto;
mod script;
mod ws;

pub use hub::{PRODUCT, PROTOCOL_VERSION, USER_AGENT};

#[derive(Debug, Clone)]
pub struct CdpConfig {
    /** never 9222: that is the owner's own Chrome */ pub port: u16,
    pub token: Option<String>,
    /// Downloads may go only into folders inside this one; None refuses every download.
    pub download_root: Option<std::path::PathBuf>,
}
impl Default for CdpConfig { fn default() -> Self { Self { port: 9477, token: None, download_root: None } } }

/// Listens on 127.0.0.1 only and blocks. Every browser context shares the factory's one jar.
pub fn serve(config: CdpConfig, pages: PageFactory) -> Result<()> { CdpServer::bind(config, pages)?.run() }
/// Listens on 127.0.0.1 only and blocks. Each browser context gets its own cookies, cache and storage.
pub fn serve_contexts(config: CdpConfig, contexts: ContextFactory) -> Result<()> { CdpServer::bind_contexts(config, contexts)?.run() }

const MAX_CONNECTIONS: usize = 64;

/// A bound server. `bind` with port 0 picks a free port; read it with `local_addr`.
pub struct CdpServer {
    listener: TcpListener,
    hub: Arc<hub::Hub>,
    stop: Arc<AtomicBool>,
    addr: SocketAddr,
}

/// Stops a running server from another thread.
#[derive(Clone)]
pub struct StopHandle { stop: Arc<AtomicBool>, addr: SocketAddr }
impl StopHandle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
    }
}

impl CdpServer {
    /// Every context shares `pages`'s one jar; use `bind_contexts` to keep contexts apart.
    pub fn bind(config: CdpConfig, pages: PageFactory) -> Result<Self> { Self::bind_contexts(config, shared_contexts(pages)) }
    pub fn bind_contexts(config: CdpConfig, contexts: ContextFactory) -> Result<Self> {
        if config.port == 9222 {
            return Err(Error::new(ErrorKind::Blocked, "port 9222 belongs to the owner's own Chrome; pick another port"));
        }
        if config.token.as_deref() == Some("") {
            return Err(Error::new(ErrorKind::Other, "an empty token would accept anyone; pass None or a real token"));
        }
        let listener = TcpListener::bind(("127.0.0.1", config.port))
            .map_err(|e| Error::new(ErrorKind::Io, format!("cannot listen on 127.0.0.1:{}: {e}", config.port)))?;
        let addr = listener.local_addr().map_err(|e| Error::new(ErrorKind::Io, e.to_string()))?;
        if addr.port() == 9222 {
            return Err(Error::new(ErrorKind::Blocked, "refusing to serve on port 9222"));
        }
        let hub = hub::Hub::new(addr.port(), config.token, contexts, config.download_root)?;
        Ok(CdpServer { listener, hub, stop: Arc::new(AtomicBool::new(false)), addr })
    }
    pub fn local_addr(&self) -> SocketAddr { self.addr }
    pub fn stop_handle(&self) -> StopHandle { StopHandle { stop: self.stop.clone(), addr: self.addr } }
    /// The `ws://` address clients connect to (what `/json/version` reports).
    pub fn browser_ws_url(&self) -> String { self.hub.ws_url(&format!("/devtools/browser/{}", self.hub.browser_id)) }

    pub fn run(self) -> Result<()> {
        let next = AtomicU64::new(1);
        let live = Arc::new(AtomicUsize::new(0));
        for s in self.listener.incoming() {
            if self.stop.load(Ordering::SeqCst) { break; }
            let Ok(mut s) = s else { continue };
            if !s.peer_addr().map_or(false, |a| a.ip().is_loopback()) { continue; }
            if live.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                http::respond(&mut s, 503, "text/plain", "Too many connections");
                continue;
            }
            let id = next.fetch_add(1, Ordering::Relaxed);
            let hub = self.hub.clone();
            let live2 = live.clone();
            live.fetch_add(1, Ordering::SeqCst);
            let spawned = std::thread::Builder::new().name("anvil-cdp-conn".into()).spawn(move || {
                http::handle(s, hub, id);
                live2.fetch_sub(1, Ordering::SeqCst);
            });
            if spawned.is_err() { live.fetch_sub(1, Ordering::SeqCst); }
        }
        Ok(())
    }
}
