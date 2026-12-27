use crate::allow::AllowHost;
use crate::guard::{check_ip_allowed, precheck_target_host, SharedResolver};
use crate::proxy::{http_connect_tunnel, socks5_connect, ProxyConfig, ProxyKind};
use anvil_types::{Error, ErrorKind, Result};
use http::Uri;
use hyper::rt::{Read, ReadBufCursor, Write};
use hyper_util::client::legacy::connect::{Connected, Connection};
use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use rustls::ClientConfig;
use rustls_platform_verifier::BuilderVerifierExt;
use std::fmt;
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;
use tower_service::Service;

pub const DEFAULT_CONNECT_TIMEOUT_MS: u64 = 10_000;

#[derive(Debug)]
pub struct NetConnectError(pub Error);

impl fmt::Display for NetConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for NetConnectError {}

#[allow(deprecated)]
pub fn build_platform_tls_config(alpn: Vec<Vec<u8>>) -> Result<Arc<ClientConfig>> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::new(ErrorKind::Tls, format!("TLS protocol version config failed: {e}")))?
        .with_platform_verifier()
        .map_err(|e| Error::new(ErrorKind::Tls, format!("platform TLS root verifier init failed: {e}")))?
        .with_no_client_auth();
    cfg.alpn_protocols = alpn;
    Ok(Arc::new(cfg))
}

#[cfg(test)]
#[allow(deprecated)]
pub fn build_tls_config_with_roots(
    roots: rustls::RootCertStore,
    alpn: Vec<Vec<u8>>,
) -> Result<Arc<ClientConfig>> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::new(ErrorKind::Tls, format!("TLS protocol version config failed: {e}")))?
        .with_root_certificates(Arc::new(roots))
        .with_no_client_auth();
    cfg.alpn_protocols = alpn;
    Ok(Arc::new(cfg))
}

pub enum NetStream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
    ProxyTlsTunnel(Box<TlsStream<TlsStream<TcpStream>>>),
}

impl AsyncRead for NetStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            NetStream::Plain(s) => Pin::new(s).poll_read(cx, buf),
            NetStream::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
            NetStream::ProxyTlsTunnel(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for NetStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            NetStream::Plain(s) => Pin::new(s).poll_write(cx, buf),
            NetStream::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
            NetStream::ProxyTlsTunnel(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            NetStream::Plain(s) => Pin::new(s).poll_flush(cx),
            NetStream::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
            NetStream::ProxyTlsTunnel(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            NetStream::Plain(s) => Pin::new(s).poll_shutdown(cx),
            NetStream::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
            NetStream::ProxyTlsTunnel(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

pub struct GuardedStream {
    io: TokioIo<NetStream>,
    is_h2: bool,
    is_proxied: bool,
}

impl Read for GuardedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, buf)
    }
}

impl Write for GuardedStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }

    fn is_write_vectored(&self) -> bool {
        self.io.is_write_vectored()
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.io).poll_write_vectored(cx, bufs)
    }
}

impl Connection for GuardedStream {
    fn connected(&self) -> Connected {
        let mut c = Connected::new();
        if self.is_h2 {
            c = c.negotiated_h2();
        }
        if self.is_proxied {
            c = c.proxy(true);
        }
        c
    }
}

#[derive(Clone)]
pub struct GuardedConnector {
    pub allow_private: bool,
    pub allow_hosts: Arc<[AllowHost]>,
    pub proxy: Option<ProxyConfig>,
    pub connect_timeout: Duration,
    pub target_tls: Arc<ClientConfig>,
    pub proxy_tls: Arc<ClientConfig>,
    pub resolver: SharedResolver,
    pub test_allowed_addr: Option<SocketAddr>,
}

impl Service<Uri> for GuardedConnector {
    type Response = GuardedStream;
    type Error = NetConnectError;
    type Future = Pin<Box<dyn Future<Output = std::result::Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<std::result::Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, dst: Uri) -> Self::Future {
        let this = self.clone();
        Box::pin(async move {
            let timeout = this.connect_timeout;
            match tokio::time::timeout(timeout, this.connect_inner(dst)).await {
                Ok(Ok(stream)) => Ok(stream),
                Ok(Err(err)) => Err(NetConnectError(err)),
                Err(_) => Err(NetConnectError(Error::new(
                    ErrorKind::Timeout,
                    format!("connect timeout after {}ms", timeout.as_millis()),
                ))),
            }
        })
    }
}

impl GuardedConnector {
    async fn connect_inner(self, dst: Uri) -> Result<GuardedStream> {
        let scheme = dst
            .scheme_str()
            .ok_or_else(|| Error::new(ErrorKind::Parse, "URI missing scheme"))?;
        let is_https = match scheme {
            "http" => false,
            "https" => true,
            other => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    format!("unsupported URI scheme: {other}"),
                ));
            }
        };

        let raw_host = dst
            .host()
            .ok_or_else(|| Error::new(ErrorKind::Parse, "URI missing host"))?;
        let host = raw_host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        let port = dst
            .port_u16()
            .unwrap_or(if is_https { 443 } else { 80 });

        if let Some(proxy) = &self.proxy {
            self.connect_via_proxy(proxy, &host, port, is_https).await
        } else {
            self.connect_direct(&host, port, is_https).await
        }
    }

    async fn resolve_target(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(vec![SocketAddr::new(ip, port)]);
        }
        self.resolver.resolve(host, port).await
    }

    async fn dial_validated_addrs(
        &self,
        host: &str,
        addrs: &[SocketAddr],
        enforce_private_guard: bool,
    ) -> Result<TcpStream> {
        if enforce_private_guard {
            for &addr in addrs {
                check_ip_allowed(addr, host, self.allow_private, &self.allow_hosts, self.test_allowed_addr)?;
            }
        }

        let mut last_err: Option<io::Error> = None;
        for &addr in addrs {
            match TcpStream::connect(addr).await {
                Ok(stream) => {
                    let _ = stream.set_nodelay(true);
                    if enforce_private_guard {
                        let peer = stream.peer_addr().map_err(|e| {
                            Error::new(
                                ErrorKind::Connect,
                                format!("failed to inspect peer address for {host}: {e}"),
                            )
                        })?;
                        check_ip_allowed(peer, host, self.allow_private, &self.allow_hosts, self.test_allowed_addr)?;
                    }
                    return Ok(stream);
                }
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }

        let cause = last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "no addresses to connect to".into());
        Err(Error::new(
            ErrorKind::Connect,
            format!("TCP connect failed for {host}: {cause}"),
        ))
    }

    async fn connect_direct(&self, host: &str, port: u16, is_https: bool) -> Result<GuardedStream> {
        if self.test_allowed_addr.is_none() {
            precheck_target_host(host, port, self.allow_private, &self.allow_hosts)?;
        }
        // Resolve DNS once, validate every IP, and connect directly to the validated SocketAddr.
        let addrs = self.resolve_target(host, port).await?;
        let tcp = self.dial_validated_addrs(host, &addrs, true).await?;

        if !is_https {
            return Ok(GuardedStream {
                io: TokioIo::new(NetStream::Plain(tcp)),
                is_h2: false,
                is_proxied: false,
            });
        }

        let server_name = make_server_name(host)?;
        let connector = TlsConnector::from(self.target_tls.clone());
        let tls = connector
            .connect(server_name, tcp)
            .await
            .map_err(|e| Error::new(ErrorKind::Tls, format!("TLS handshake failed for {host}: {e}")))?;
        let is_h2 = tls.get_ref().1.alpn_protocol() == Some(b"h2");
        Ok(GuardedStream {
            io: TokioIo::new(NetStream::Tls(Box::new(tls))),
            is_h2,
            is_proxied: false,
        })
    }

    async fn connect_via_proxy(
        &self,
        proxy: &ProxyConfig,
        target_host: &str,
        target_port: u16,
        is_https: bool,
    ) -> Result<GuardedStream> {
        // Guard target against private addresses even when using a proxy.
        if self.test_allowed_addr.is_none() {
            precheck_target_host(target_host, target_port, self.allow_private, &self.allow_hosts)?;
        }

        let mut resolved_target_ip: Option<IpAddr> = None;
        let need_local_resolve =
            (!self.allow_private && proxy.kind != ProxyKind::Socks5h)
                || proxy.kind == ProxyKind::Socks5;
        if need_local_resolve {
            let target_addrs = self.resolve_target(target_host, target_port).await?;
            for &addr in &target_addrs {
                check_ip_allowed(addr, target_host, self.allow_private, &self.allow_hosts, self.test_allowed_addr)?;
            }
            if proxy.kind == ProxyKind::Socks5 {
                resolved_target_ip = target_addrs.first().map(SocketAddr::ip);
            }
        }

        let proxy_addrs = self.resolve_target(&proxy.host, proxy.port).await?;
        let mut tcp = self
            .dial_validated_addrs(&proxy.host, &proxy_addrs, false)
            .await
            .map_err(|e| {
                Error::new(
                    ErrorKind::Connect,
                    format!("failed connecting to proxy {}:{}: {}", proxy.host, proxy.port, e.message),
                )
            })?;

        let auth_hdr = proxy.basic_auth_header();

        match proxy.kind {
            ProxyKind::Http => {
                if !is_https {
                    Ok(GuardedStream {
                        io: TokioIo::new(NetStream::Plain(tcp)),
                        is_h2: false,
                        is_proxied: true,
                    })
                } else {
                    http_connect_tunnel(&mut tcp, target_host, target_port, auth_hdr.as_deref())
                        .await?;
                    let server_name = make_server_name(target_host)?;
                    let connector = TlsConnector::from(self.target_tls.clone());
                    let tls = connector.connect(server_name, tcp).await.map_err(|e| {
                        Error::new(
                            ErrorKind::Tls,
                            format!("TLS handshake over HTTP proxy failed for {target_host}: {e}"),
                        )
                    })?;
                    let is_h2 = tls.get_ref().1.alpn_protocol() == Some(b"h2");
                    Ok(GuardedStream {
                        io: TokioIo::new(NetStream::Tls(Box::new(tls))),
                        is_h2,
                        is_proxied: false,
                    })
                }
            }
            ProxyKind::Https => {
                let proxy_server_name = make_server_name(&proxy.host)?;
                let outer_connector = TlsConnector::from(self.proxy_tls.clone());
                let mut outer_tls =
                    outer_connector
                        .connect(proxy_server_name, tcp)
                        .await
                        .map_err(|e| {
                            Error::new(
                                ErrorKind::Tls,
                                format!("TLS handshake with HTTPS proxy {} failed: {e}", proxy.host),
                            )
                        })?;

                if !is_https {
                    Ok(GuardedStream {
                        io: TokioIo::new(NetStream::Tls(Box::new(outer_tls))),
                        is_h2: false,
                        is_proxied: true,
                    })
                } else {
                    http_connect_tunnel(
                        &mut outer_tls,
                        target_host,
                        target_port,
                        auth_hdr.as_deref(),
                    )
                    .await?;
                    let target_server_name = make_server_name(target_host)?;
                    let inner_connector = TlsConnector::from(self.target_tls.clone());
                    let inner_tls = inner_connector
                        .connect(target_server_name, outer_tls)
                        .await
                        .map_err(|e| {
                            Error::new(
                                ErrorKind::Tls,
                                format!(
                                    "TLS handshake over HTTPS proxy tunnel failed for {target_host}: {e}"
                                ),
                            )
                        })?;
                    let is_h2 = inner_tls.get_ref().1.alpn_protocol() == Some(b"h2");
                    Ok(GuardedStream {
                        io: TokioIo::new(NetStream::ProxyTlsTunnel(Box::new(inner_tls))),
                        is_h2,
                        is_proxied: false,
                    })
                }
            }
            ProxyKind::Socks5 | ProxyKind::Socks5h => {
                socks5_connect(
                    &mut tcp,
                    target_host,
                    target_port,
                    resolved_target_ip,
                    proxy.auth.as_ref(),
                )
                .await?;
                if !is_https {
                    Ok(GuardedStream {
                        io: TokioIo::new(NetStream::Plain(tcp)),
                        is_h2: false,
                        is_proxied: false,
                    })
                } else {
                    let server_name = make_server_name(target_host)?;
                    let connector = TlsConnector::from(self.target_tls.clone());
                    let tls = connector.connect(server_name, tcp).await.map_err(|e| {
                        Error::new(
                            ErrorKind::Tls,
                            format!("TLS handshake over SOCKS5 proxy failed for {target_host}: {e}"),
                        )
                    })?;
                    let is_h2 = tls.get_ref().1.alpn_protocol() == Some(b"h2");
                    Ok(GuardedStream {
                        io: TokioIo::new(NetStream::Tls(Box::new(tls))),
                        is_h2,
                        is_proxied: false,
                    })
                }
            }
        }
    }
}

fn make_server_name(host: &str) -> Result<ServerName<'static>> {
    ServerName::try_from(host.to_string()).map_err(|e| {
        Error::new(
            ErrorKind::Tls,
            format!("invalid TLS server name '{host}': {e}"),
        )
    })
}

pub fn classify_hyper_client_error(err: hyper_util::client::legacy::Error) -> Error {
    // Walk the source chain first so our own typed NetConnectError is preserved verbatim.
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(&err);
    while let Some(source) = cur {
        if let Some(net_err) = source.downcast_ref::<NetConnectError>() {
            return net_err.0.clone();
        }
        if let Some(tls_err) = source.downcast_ref::<rustls::Error>() {
            return Error::new(ErrorKind::Tls, format!("TLS error: {tls_err}"));
        }
        if let Some(hyper_err) = source.downcast_ref::<hyper::Error>() {
            if hyper_err.is_timeout() {
                return Error::new(ErrorKind::Timeout, format!("HTTP timeout: {hyper_err}"));
            }
            if hyper_err.is_incomplete_message() {
                return Error::new(
                    ErrorKind::Http,
                    format!("incomplete HTTP response (connection closed early): {hyper_err}"),
                );
            }
            if hyper_err.is_parse() || hyper_err.is_parse_status() {
                return Error::new(ErrorKind::Http, format!("HTTP parse error: {hyper_err}"));
            }
            if hyper_err.is_closed() || hyper_err.is_canceled() {
                return Error::new(ErrorKind::Io, format!("connection closed: {hyper_err}"));
            }
        }
        if let Some(io_err) = source.downcast_ref::<io::Error>() {
            if io_err.kind() == io::ErrorKind::TimedOut {
                return Error::new(ErrorKind::Timeout, format!("I/O timeout: {io_err}"));
            }
        }
        cur = source.source();
    }

    if err.is_connect() {
        Error::new(ErrorKind::Connect, format!("connection error: {err}"))
    } else {
        Error::new(ErrorKind::Http, format!("HTTP request failed: {err}"))
    }
}
