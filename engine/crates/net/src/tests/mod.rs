mod allow_host;
mod cookies_cache_robots;
mod http_core;
mod redirects_and_special;
mod security_proxies_lifecycle;

use crate::guard::DnsResolver;
use crate::{Client, NetConfig, NetOptions};
use anvil_types::{Error, ErrorKind, Result};
use bytes::Bytes;
use http::{Request as HttpRequest, Response as HttpResponse, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as AutoBuilder;
use hyper::server::conn::http1;
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::RootCertStore;
use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio_rustls::TlsAcceptor;

pub struct TestServer {
    pub addr: SocketAddr,
    pub requests: Arc<AtomicUsize>,
    pub connections: Arc<AtomicUsize>,
    pub max_concurrent: Arc<AtomicUsize>,
    _rt: Runtime,
}

impl TestServer {
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    pub fn https_url(&self, path: &str) -> String {
        format!("https://{}{}", self.addr, path)
    }
}

pub type BoxHandler = Arc<
    dyn Fn(
            HttpRequest<Bytes>,
        ) -> Pin<Box<dyn Future<Output = HttpResponse<Full<Bytes>>> + Send>>
        + Send
        + Sync,
>;

pub fn spawn_http_server<F, Fut>(handler: F) -> TestServer
where
    F: Fn(HttpRequest<Bytes>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = HttpResponse<Full<Bytes>>> + Send + 'static,
{
    let handler: BoxHandler = Arc::new(move |req| Box::pin(handler(req)));
    let rt = Runtime::new().expect("test runtime");
    let requests = Arc::new(AtomicUsize::new(0));
    let connections = Arc::new(AtomicUsize::new(0));
    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_concurrent = Arc::new(AtomicUsize::new(0));

    let addr = rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let reqs = requests.clone();
        let conns = connections.clone();
        let infl = in_flight.clone();
        let maxc = max_concurrent.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                conns.fetch_add(1, Ordering::SeqCst);
                let h = handler.clone();
                let reqs = reqs.clone();
                let infl = infl.clone();
                let maxc = maxc.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let svc = service_fn(move |req: HttpRequest<Incoming>| {
                        let h = h.clone();
                        let reqs = reqs.clone();
                        let infl = infl.clone();
                        let maxc = maxc.clone();
                        async move {
                            reqs.fetch_add(1, Ordering::SeqCst);
                            let cur = infl.fetch_add(1, Ordering::SeqCst) + 1;
                            maxc.fetch_max(cur, Ordering::SeqCst);
                            let (parts, body) = req.into_parts();
                            let bytes = body
                                .collect()
                                .await
                                .map(|c| c.to_bytes())
                                .unwrap_or_default();
                            let full_req = HttpRequest::from_parts(parts, bytes);
                            let resp = h(full_req).await;
                            infl.fetch_sub(1, Ordering::SeqCst);
                            Ok::<_, std::convert::Infallible>(resp)
                        }
                    });
                    let _ = http1::Builder::new()
                        .keep_alive(true)
                        .serve_connection(io, svc)
                        .await;
                });
            }
        });
        addr
    });

    TestServer {
        addr,
        requests,
        connections,
        max_concurrent,
        _rt: rt,
    }
}

pub struct TlsMaterial {
    pub roots: RootCertStore,
    pub server_config: Arc<rustls::ServerConfig>,
}

#[allow(deprecated)]
pub fn generate_test_tls(sans: Vec<String>, alpn: Vec<Vec<u8>>) -> TlsMaterial {
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("ca params");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_key = KeyPair::generate().expect("ca key");
    let ca_cert = ca_params.self_signed(&ca_key).expect("ca self_signed");
    let issuer = Issuer::new(ca_params, ca_key);

    let leaf_params = CertificateParams::new(sans).expect("leaf params");
    let leaf_key = KeyPair::generate().expect("leaf key");
    let leaf_cert = leaf_params.signed_by(&leaf_key, &issuer).expect("signed_by");

    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(ca_cert.der().to_vec()))
        .expect("add root");

    let certs = vec![
        CertificateDer::from(leaf_cert.der().to_vec()),
        CertificateDer::from(ca_cert.der().to_vec()),
    ];
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));

    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut server_cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("tls versions")
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .expect("server cert");
    server_cfg.alpn_protocols = alpn;

    TlsMaterial {
        roots,
        server_config: Arc::new(server_cfg),
    }
}

pub fn spawn_tls_server<F, Fut>(
    sans: Vec<String>,
    alpn: Vec<Vec<u8>>,
    handler: F,
) -> (TestServer, RootCertStore)
where
    F: Fn(HttpRequest<Bytes>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = HttpResponse<Full<Bytes>>> + Send + 'static,
{
    let mat = generate_test_tls(sans, alpn);
    let acceptor = TlsAcceptor::from(mat.server_config);
    let handler: BoxHandler = Arc::new(move |req| Box::pin(handler(req)));
    let rt = Runtime::new().expect("test runtime");
    let requests = Arc::new(AtomicUsize::new(0));
    let connections = Arc::new(AtomicUsize::new(0));
    let max_concurrent = Arc::new(AtomicUsize::new(0));

    let addr = rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let reqs = requests.clone();
        let conns = connections.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                conns.fetch_add(1, Ordering::SeqCst);
                let acceptor = acceptor.clone();
                let h = handler.clone();
                let reqs = reqs.clone();
                tokio::spawn(async move {
                    let Ok(tls_stream) = acceptor.accept(stream).await else {
                        return;
                    };
                    let io = TokioIo::new(tls_stream);
                    let svc = service_fn(move |req: HttpRequest<Incoming>| {
                        let h = h.clone();
                        let reqs = reqs.clone();
                        async move {
                            reqs.fetch_add(1, Ordering::SeqCst);
                            let (parts, body) = req.into_parts();
                            let bytes = body
                                .collect()
                                .await
                                .map(|c| c.to_bytes())
                                .unwrap_or_default();
                            let full_req = HttpRequest::from_parts(parts, bytes);
                            Ok::<_, std::convert::Infallible>(h(full_req).await)
                        }
                    });
                    let _ = AutoBuilder::new(TokioExecutor::new())
                        .serve_connection(io, svc)
                        .await;
                });
            }
        });
        addr
    });

    (
        TestServer {
            addr,
            requests,
            connections,
            max_concurrent,
            _rt: rt,
        },
        mat.roots,
    )
}

pub struct RawTcpServer {
    pub addr: SocketAddr,
    _rt: Runtime,
}

pub fn spawn_raw_tcp_server<F, Fut>(handler: F) -> RawTcpServer
where
    F: Fn(TcpStream) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let handler = Arc::new(handler);
    let rt = Runtime::new().expect("raw tcp runtime");
    let addr = rt.block_on(async {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let h = handler.clone();
                tokio::spawn(async move {
                    h(stream).await;
                });
            }
        });
        addr
    });
    RawTcpServer { addr, _rt: rt }
}

pub fn spawn_http_proxy(expected_auth: Option<String>, tls: Option<Arc<rustls::ServerConfig>>) -> RawTcpServer {
    let acceptor = tls.map(TlsAcceptor::from);
    spawn_raw_tcp_server(move |tcp| {
        let expected_auth = expected_auth.clone();
        let acceptor = acceptor.clone();
        async move {
            if let Some(acc) = acceptor {
                if let Ok(stream) = acc.accept(tcp).await {
                    handle_http_proxy_conn(stream, expected_auth).await;
                }
            } else {
                handle_http_proxy_conn(tcp, expected_auth).await;
            }
        }
    })
}

async fn handle_http_proxy_conn<S>(mut client: S, expected_auth: Option<String>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut header_buf = Vec::new();
    let mut b = [0u8; 1];
    while !header_buf.ends_with(b"\r\n\r\n") {
        match client.read(&mut b).await {
            Ok(1) => header_buf.push(b[0]),
            _ => return,
        }
        if header_buf.len() > 16384 {
            return;
        }
    }
    let header_text = String::from_utf8_lossy(&header_buf);
    let mut lines = header_text.lines();
    let Some(request_line) = lines.next() else {
        return;
    };

    if let Some(ref want) = expected_auth {
        let has_auth = header_text
            .lines()
            .any(|l| l.to_ascii_lowercase().starts_with("proxy-authorization:") && l.contains(want));
        if !has_auth {
            let _ = client
                .write_all(b"HTTP/1.1 407 Proxy Auth Required\r\nContent-Length: 0\r\n\r\n")
                .await;
            return;
        }
    }

    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 3 {
        return;
    }

    if parts[0].eq_ignore_ascii_case("CONNECT") {
        let target = parts[1];
        if let Ok(mut upstream) = TcpStream::connect(target).await {
            let _ = client
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await;
            let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        } else {
            let _ = client
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                .await;
        }
        return;
    }

    // Plain HTTP absolute-URI proxy forwarding.
    let Ok(url) = url::Url::parse(parts[1]) else {
        return;
    };
    let Some(host) = url.host_str() else {
        return;
    };
    let port = url.port_or_known_default().unwrap_or(80);
    let Ok(mut upstream) = TcpStream::connect((host, port)).await else {
        let _ = client
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
            .await;
        return;
    };

    let path = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    };
    let mut forwarded = format!("{} {} HTTP/1.1\r\n", parts[0], path);
    for line in header_text.lines().skip(1) {
        if line.is_empty() {
            break;
        }
        if line.to_ascii_lowercase().starts_with("proxy-") {
            continue;
        }
        forwarded.push_str(line);
        forwarded.push_str("\r\n");
    }
    forwarded.push_str("Connection: close\r\n\r\n");

    if upstream.write_all(forwarded.as_bytes()).await.is_ok() {
        let mut resp = Vec::new();
        let _ = upstream.read_to_end(&mut resp).await;
        let _ = client.write_all(&resp).await;
    }
}

pub fn spawn_socks5_proxy(expected_auth: Option<(String, String)>) -> RawTcpServer {
    spawn_raw_tcp_server(move |mut client| {
        let expected_auth = expected_auth.clone();
        async move {
            let mut hdr = [0u8; 2];
            if client.read_exact(&mut hdr).await.is_err() || hdr[0] != 0x05 {
                return;
            }
            let mut methods = vec![0u8; hdr[1] as usize];
            if client.read_exact(&mut methods).await.is_err() {
                return;
            }

            if let Some((ref want_u, ref want_p)) = expected_auth {
                if !methods.contains(&0x02) {
                    let _ = client.write_all(&[0x05, 0xff]).await;
                    return;
                }
                if client.write_all(&[0x05, 0x02]).await.is_err() {
                    return;
                }
                let mut auth_hdr = [0u8; 2];
                if client.read_exact(&mut auth_hdr).await.is_err() {
                    return;
                }
                let mut user = vec![0u8; auth_hdr[1] as usize];
                if client.read_exact(&mut user).await.is_err() {
                    return;
                }
                let mut plen = [0u8; 1];
                if client.read_exact(&mut plen).await.is_err() {
                    return;
                }
                let mut pass = vec![0u8; plen[0] as usize];
                if client.read_exact(&mut pass).await.is_err() {
                    return;
                }
                if user == want_u.as_bytes() && pass == want_p.as_bytes() {
                    let _ = client.write_all(&[0x01, 0x00]).await;
                } else {
                    let _ = client.write_all(&[0x01, 0x01]).await;
                    return;
                }
            } else if client.write_all(&[0x05, 0x00]).await.is_err() {
                return;
            }

            let mut req_hdr = [0u8; 4];
            if client.read_exact(&mut req_hdr).await.is_err() || req_hdr[1] != 0x01 {
                return;
            }
            let target_host = match req_hdr[3] {
                0x01 => {
                    let mut ip = [0u8; 4];
                    if client.read_exact(&mut ip).await.is_err() {
                        return;
                    }
                    IpAddr::V4(Ipv4Addr::from(ip)).to_string()
                }
                0x04 => {
                    let mut ip = [0u8; 16];
                    if client.read_exact(&mut ip).await.is_err() {
                        return;
                    }
                    IpAddr::V6(Ipv6Addr::from(ip)).to_string()
                }
                0x03 => {
                    let mut len = [0u8; 1];
                    if client.read_exact(&mut len).await.is_err() {
                        return;
                    }
                    let mut dom = vec![0u8; len[0] as usize];
                    if client.read_exact(&mut dom).await.is_err() {
                        return;
                    }
                    String::from_utf8_lossy(&dom).into_owned()
                }
                _ => return,
            };
            let mut port_bytes = [0u8; 2];
            if client.read_exact(&mut port_bytes).await.is_err() {
                return;
            }
            let target_port = u16::from_be_bytes(port_bytes);

            let connect_host = if target_host == "socks-alias.test" {
                "127.0.0.1".to_string()
            } else {
                target_host
            };

            match TcpStream::connect((connect_host.as_str(), target_port)).await {
                Ok(mut upstream) => {
                    let _ = client
                        .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                        .await;
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                }
                Err(_) => {
                    let _ = client
                        .write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                        .await;
                }
            }
        }
    })
}

pub struct ScriptedResolver {
    responses: Mutex<HashMap<String, Vec<Vec<SocketAddr>>>>,
    calls: AtomicUsize,
}

impl ScriptedResolver {
    pub fn new(map: HashMap<String, Vec<Vec<SocketAddr>>>) -> Self {
        Self {
            responses: Mutex::new(map),
            calls: AtomicUsize::new(0),
        }
    }

    pub fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl DnsResolver for ScriptedResolver {
    fn resolve(
        &self,
        host: &str,
        port: u16,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SocketAddr>>> + Send + '_>> {
        let host = host.to_ascii_lowercase();
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let mut guard = self.responses.lock().unwrap();
            if let Some(queue) = guard.get_mut(&host) {
                if !queue.is_empty() {
                    let addrs = if queue.len() > 1 {
                        queue.remove(0)
                    } else {
                        queue[0].clone()
                    };
                    let mapped = addrs
                        .into_iter()
                        .map(|a| {
                            if a.port() == 0 {
                                SocketAddr::new(a.ip(), port)
                            } else {
                                a
                            }
                        })
                        .collect();
                    return Ok(mapped);
                }
            }
            Err(Error::new(
                ErrorKind::Dns,
                format!("mock DNS: no entry for {host}"),
            ))
        })
    }
}

pub fn local_client() -> Client {
    Client::new(NetConfig {
        allow_private: true,
        ..Default::default()
    })
    .expect("local client")
}

pub fn local_client_with_opts(config: NetConfig, options: NetOptions) -> Client {
    Client::with_options(config, options).expect("client with options")
}

pub fn text_resp(status: StatusCode, body: impl Into<Bytes>) -> HttpResponse<Full<Bytes>> {
    HttpResponse::builder()
        .status(status)
        .header("content-type", "text/plain")
        .body(Full::new(body.into()))
        .unwrap()
}
