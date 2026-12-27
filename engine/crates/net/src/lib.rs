//! HTTP client: TLS by rustls, cookies, redirects, compression, cache, limits, private-address guard.
mod allow;
mod cache;
mod cookies;
mod decode;
mod engine;
mod guard;
mod proxy;
mod robots;
mod special;
mod transport;

#[cfg(test)]
mod tests;

pub use allow::AllowHost;
use anvil_types::*;
use cache::{HttpCache, DEFAULT_CACHE_MAX_BYTES};
use cookies::CookieJar;
use engine::{execute_fetch, CallbackGuard, EngineState};
use guard::{SharedResolver, SystemDnsResolver};
use hyper_util::client::legacy::Client as HyperClient;
use hyper_util::rt::TokioExecutor;
use proxy::ProxyConfig;
use robots::RobotsCache;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;
use transport::{build_platform_tls_config, GuardedConnector, DEFAULT_CONNECT_TIMEOUT_MS};
use url::Url;

#[derive(Debug, Clone)]
pub struct NetConfig {
    pub user_agent: String,
    pub proxy: Option<String>,
    /** loopback, LAN and link-local, except cloud metadata */
    pub allow_private: bool,
    /** private hosts opened by name, one at a time */
    pub allow_hosts: Vec<AllowHost>,
    pub obey_robots: bool,
    pub max_body: usize,
    pub max_per_host: usize,
    pub block_hosts: Vec<String>,
}

impl Default for NetConfig {
    fn default() -> Self {
        Self {
            user_agent: concat!("Mozilla/5.0 (compatible; Anvil/", env!("CARGO_PKG_VERSION"), ")")
                .into(),
            proxy: None,
            allow_private: false,
            allow_hosts: vec![],
            obey_robots: false,
            max_body: 50 << 20,
            max_per_host: 6,
            block_hosts: vec![],
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NetOptions {
    pub connect_timeout_ms: u64,
    pub cache_max_bytes: usize,
}

impl Default for NetOptions {
    fn default() -> Self {
        Self {
            connect_timeout_ms: DEFAULT_CONNECT_TIMEOUT_MS,
            cache_max_bytes: DEFAULT_CACHE_MAX_BYTES,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub expires: Option<i64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: String,
}

pub struct Client {
    runtime: Mutex<Option<tokio::runtime::Runtime>>,
    handle: tokio::runtime::Handle,
    shutdown_tx: watch::Sender<bool>,
    is_shutdown: AtomicBool,
    state: Arc<EngineState>,
}

impl Client {
    pub fn new(config: NetConfig) -> Result<Self> {
        Self::with_options(config, NetOptions::default())
    }

    pub fn with_options(config: NetConfig, options: NetOptions) -> Result<Self> {
        let target_tls =
            build_platform_tls_config(vec![b"h2".to_vec(), b"http/1.1".to_vec()])?;
        let proxy_tls = build_platform_tls_config(vec![b"http/1.1".to_vec()])?;
        Self::build_internal(
            config,
            options,
            target_tls,
            proxy_tls,
            Arc::new(SystemDnsResolver),
            None,
        )
    }

    fn build_internal(
        config: NetConfig,
        options: NetOptions,
        target_tls: Arc<rustls::ClientConfig>,
        proxy_tls: Arc<rustls::ClientConfig>,
        resolver: SharedResolver,
        test_allowed_addr: Option<std::net::SocketAddr>,
    ) -> Result<Self> {
        let proxy = match config.proxy.as_deref() {
            Some(raw) if !raw.trim().is_empty() => Some(ProxyConfig::parse(raw)?),
            _ => None,
        };

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("anvil-net")
            .build()
            .map_err(|e| Error::new(ErrorKind::Io, format!("failed creating async runtime: {e}")))?;
        let handle = runtime.handle().clone();

        let connector = GuardedConnector {
            allow_private: config.allow_private,
            allow_hosts: config.allow_hosts.clone().into(),
            proxy: proxy.clone(),
            connect_timeout: Duration::from_millis(options.connect_timeout_ms.max(1)),
            target_tls,
            proxy_tls,
            resolver,
            test_allowed_addr,
        };

        let hyper = HyperClient::builder(TokioExecutor::new())
            .pool_max_idle_per_host(config.max_per_host)
            .pool_idle_timeout(Duration::from_secs(90))
            .http2_adaptive_window(true)
            .build(connector);

        let state = Arc::new(EngineState {
            config,
            proxy,
            hyper,
            cookies: CookieJar::new(),
            cache: HttpCache::new(options.cache_max_bytes),
            robots: RobotsCache::new(),
            host_limits: Mutex::new(HashMap::new()),
            #[cfg(test)]
            panic_on_url_prefix: None,
        });

        let (shutdown_tx, _rx) = watch::channel(false);

        Ok(Self {
            runtime: Mutex::new(Some(runtime)),
            handle,
            shutdown_tx,
            is_shutdown: AtomicBool::new(false),
            state,
        })
    }

    pub fn cookies(&self) -> Vec<Cookie> {
        self.state.cookies.snapshot()
    }

    pub fn set_cookies(&self, cookies: Vec<Cookie>) {
        self.state.cookies.replace_all(cookies);
    }

    #[cfg(test)]
    pub(crate) fn new_for_test(
        config: NetConfig,
        options: NetOptions,
        test_roots: Option<rustls::RootCertStore>,
        resolver: Option<SharedResolver>,
        test_allowed_addr: Option<std::net::SocketAddr>,
        panic_on_url_prefix: Option<String>,
    ) -> Result<Self> {
        let (target_tls, proxy_tls) = match test_roots {
            Some(roots) => (
                transport::build_tls_config_with_roots(
                    roots.clone(),
                    vec![b"h2".to_vec(), b"http/1.1".to_vec()],
                )?,
                transport::build_tls_config_with_roots(roots, vec![b"http/1.1".to_vec()])?,
            ),
            None => (
                build_platform_tls_config(vec![b"h2".to_vec(), b"http/1.1".to_vec()])?,
                build_platform_tls_config(vec![b"http/1.1".to_vec()])?,
            ),
        };
        let mut client = Self::build_internal(
            config,
            options,
            target_tls,
            proxy_tls,
            resolver.unwrap_or_else(|| Arc::new(SystemDnsResolver)),
            test_allowed_addr,
        )?;
        if let Some(prefix) = panic_on_url_prefix {
            if let Some(state_mut) = Arc::get_mut(&mut client.state) {
                state_mut.panic_on_url_prefix = Some(prefix);
            }
        }
        Ok(client)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.is_shutdown.store(true, Ordering::Release);
        let _ = self.shutdown_tx.send(true);
        let rt = self
            .runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(rt) = rt {
            if tokio::runtime::Handle::try_current().is_ok() {
                // Dropping a Tokio runtime inside a runtime worker panics; offload cleanly.
                let _ = std::thread::Builder::new()
                    .name("anvil-net-shutdown".into())
                    .spawn(move || rt.shutdown_timeout(Duration::from_millis(500)));
            } else {
                rt.shutdown_timeout(Duration::from_millis(500));
            }
        }
    }
}

async fn wait_for_shutdown(rx: &mut watch::Receiver<bool>) {
    while !*rx.borrow() {
        if rx.changed().await.is_err() {
            break;
        }
    }
}

impl Fetcher for Client {
    fn fetch(&self, req: Request, done: FetchCallback) {
        let guard = CallbackGuard::new(done);
        if self.is_shutdown.load(Ordering::Acquire) {
            guard.finish(Err(Error::new(
                ErrorKind::Other,
                "fetch aborted: client is shut down",
            )));
            return;
        }

        let state = self.state.clone();
        let mut shutdown_rx = self.shutdown_tx.subscribe();
        self.handle.spawn(async move {
            let guard = guard;
            if *shutdown_rx.borrow() {
                guard.finish(Err(Error::new(
                    ErrorKind::Other,
                    "fetch aborted due to client shutdown",
                )));
                return;
            }
            let result = tokio::select! {
                biased;
                _ = wait_for_shutdown(&mut shutdown_rx) => {
                    Err(Error::new(ErrorKind::Other, "fetch aborted due to client shutdown"))
                }
                res = execute_fetch(state, req) => res,
            };
            guard.finish(result);
        });
    }

    fn cookies_for_script(&self, url: &str) -> String {
        self.state.cookies.cookies_for_script(url)
    }

    fn set_cookie_from_script(&self, url: &str, cookie: &str) {
        if let Ok(parsed) = Url::parse(url.trim()) {
            self.state.cookies.store_from_script(&parsed, cookie);
        }
    }

    fn cookies(&self) -> Result<Vec<BrowserCookie>> {
        Ok(self.state.cookies.snapshot_browser())
    }

    fn set_cookies(&self, all: Vec<BrowserCookie>) -> Result<()> {
        self.state.cookies.replace_browser(all);
        Ok(())
    }
}
