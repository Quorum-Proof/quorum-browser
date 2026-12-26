use anvil_types::{Error, ErrorKind, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use percent_encoding::percent_decode_str;
use std::net::IpAddr;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use url::Url;

const MAX_CONNECT_HEADER_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyKind {
    Http,
    Https,
    Socks5,
    Socks5h,
}

#[derive(Debug, Clone)]
pub struct ProxyConfig {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub auth: Option<(String, String)>,
}

impl ProxyConfig {
    pub fn parse(raw: &str) -> Result<Self> {
        let url = Url::parse(raw.trim()).map_err(|e| {
            Error::new(ErrorKind::Parse, format!("invalid proxy URL '{raw}': {e}"))
        })?;
        let (kind, default_port) = match url.scheme().to_ascii_lowercase().as_str() {
            "http" => (ProxyKind::Http, 80),
            "https" => (ProxyKind::Https, 443),
            "socks5" => (ProxyKind::Socks5, 1080),
            "socks5h" => (ProxyKind::Socks5h, 1080),
            other => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    format!("unsupported proxy scheme: {other}"),
                ));
            }
        };
        let host = url
            .host_str()
            .ok_or_else(|| Error::new(ErrorKind::Parse, format!("proxy URL missing host: {raw}")))?
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        if host.is_empty() {
            return Err(Error::new(
                ErrorKind::Parse,
                format!("proxy URL has empty host: {raw}"),
            ));
        }
        let port = url.port().unwrap_or(default_port);

        let auth = if !url.username().is_empty() || url.password().is_some() {
            let user = percent_decode_str(url.username())
                .decode_utf8_lossy()
                .into_owned();
            let pass = url
                .password()
                .map(|p| percent_decode_str(p).decode_utf8_lossy().into_owned())
                .unwrap_or_default();
            Some((user, pass))
        } else {
            None
        };

        Ok(Self {
            kind,
            host,
            port,
            auth,
        })
    }

    pub fn basic_auth_header(&self) -> Option<String> {
        let (user, pass) = self.auth.as_ref()?;
        let encoded = STANDARD.encode(format!("{user}:{pass}"));
        Some(format!("Basic {encoded}"))
    }
}

pub fn format_authority(host: &str, port: u16) -> String {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.contains(':') {
        format!("[{bare}]:{port}")
    } else {
        format!("{bare}:{port}")
    }
}

pub async fn http_connect_tunnel<S>(
    stream: &mut S,
    target_host: &str,
    target_port: u16,
    auth_header: Option<&str>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let authority = format_authority(target_host, target_port);
    let mut req = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if let Some(auth) = auth_header {
        req.push_str("Proxy-Authorization: ");
        req.push_str(auth);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| Error::new(ErrorKind::Connect, format!("failed writing proxy CONNECT: {e}")))?;
    stream
        .flush()
        .await
        .map_err(|e| Error::new(ErrorKind::Connect, format!("failed flushing proxy CONNECT: {e}")))?;

    // Read byte-by-byte up to \r\n\r\n so no tunneled bytes are over-read.
    let mut buf = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    loop {
        let n = stream.read(&mut byte).await.map_err(|e| {
            Error::new(
                ErrorKind::Connect,
                format!("failed reading proxy CONNECT response: {e}"),
            )
        })?;
        if n == 0 {
            return Err(Error::new(
                ErrorKind::Connect,
                "proxy closed connection during CONNECT handshake",
            ));
        }
        buf.push(byte[0]);
        if buf.len() > MAX_CONNECT_HEADER_BYTES {
            return Err(Error::new(
                ErrorKind::Http,
                "proxy CONNECT response header exceeded 16 KiB limit",
            ));
        }
        if buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }

    let text = String::from_utf8_lossy(&buf);
    let status_line = text.lines().next().unwrap_or("").trim();
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Http,
                format!("malformed proxy CONNECT status line: '{status_line}'"),
            )
        })?;

    if !(200..300).contains(&status_code) {
        return Err(Error::new(
            ErrorKind::Connect,
            format!("proxy CONNECT to {authority} failed: {status_line}"),
        ));
    }

    Ok(())
}

pub async fn socks5_connect<S>(
    stream: &mut S,
    target_host: &str,
    target_port: u16,
    resolved_ip: Option<IpAddr>,
    auth: Option<&(String, String)>,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let greeting: &[u8] = if auth.is_some() {
        &[0x05, 0x02, 0x00, 0x02]
    } else {
        &[0x05, 0x01, 0x00]
    };
    stream
        .write_all(greeting)
        .await
        .map_err(|e| Error::new(ErrorKind::Connect, format!("SOCKS5 greeting write failed: {e}")))?;
    stream
        .flush()
        .await
        .map_err(|e| Error::new(ErrorKind::Connect, format!("SOCKS5 greeting flush failed: {e}")))?;

    let mut method_resp = [0u8; 2];
    stream
        .read_exact(&mut method_resp)
        .await
        .map_err(|e| Error::new(ErrorKind::Connect, format!("SOCKS5 greeting read failed: {e}")))?;
    if method_resp[0] != 0x05 {
        return Err(Error::new(
            ErrorKind::Connect,
            format!("SOCKS5 invalid version in greeting: 0x{:02x}", method_resp[0]),
        ));
    }

    match method_resp[1] {
        0x00 => {}
        0x02 => {
            let (user, pass) = auth.ok_or_else(|| {
                Error::new(
                    ErrorKind::Connect,
                    "SOCKS5 proxy requires username/password authentication",
                )
            })?;
            if user.len() > 255 || pass.len() > 255 {
                return Err(Error::new(
                    ErrorKind::Parse,
                    "SOCKS5 username or password exceeds 255 bytes",
                ));
            }
            let mut auth_req = Vec::with_capacity(3 + user.len() + pass.len());
            auth_req.push(0x01);
            auth_req.push(user.len() as u8);
            auth_req.extend_from_slice(user.as_bytes());
            auth_req.push(pass.len() as u8);
            auth_req.extend_from_slice(pass.as_bytes());
            stream.write_all(&auth_req).await.map_err(|e| {
                Error::new(ErrorKind::Connect, format!("SOCKS5 auth write failed: {e}"))
            })?;
            stream.flush().await.map_err(|e| {
                Error::new(ErrorKind::Connect, format!("SOCKS5 auth flush failed: {e}"))
            })?;

            let mut auth_resp = [0u8; 2];
            stream.read_exact(&mut auth_resp).await.map_err(|e| {
                Error::new(ErrorKind::Connect, format!("SOCKS5 auth read failed: {e}"))
            })?;
            if auth_resp[1] != 0x00 {
                return Err(Error::new(
                    ErrorKind::Connect,
                    "SOCKS5 proxy username/password authentication rejected",
                ));
            }
        }
        other => {
            return Err(Error::new(
                ErrorKind::Connect,
                format!("SOCKS5 proxy rejected authentication methods (0x{other:02x})"),
            ));
        }
    }

    let mut connect_req = Vec::with_capacity(32);
    connect_req.extend_from_slice(&[0x05, 0x01, 0x00]);
    if let Some(ip) = resolved_ip {
        match ip {
            IpAddr::V4(v4) => {
                connect_req.push(0x01);
                connect_req.extend_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                connect_req.push(0x04);
                connect_req.extend_from_slice(&v6.octets());
            }
        }
    } else {
        let host_bytes = target_host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .as_bytes();
        if host_bytes.is_empty() || host_bytes.len() > 255 {
            return Err(Error::new(
                ErrorKind::Parse,
                format!("invalid SOCKS5 target host length: {}", host_bytes.len()),
            ));
        }
        connect_req.push(0x03);
        connect_req.push(host_bytes.len() as u8);
        connect_req.extend_from_slice(host_bytes);
    }
    connect_req.extend_from_slice(&target_port.to_be_bytes());

    stream
        .write_all(&connect_req)
        .await
        .map_err(|e| Error::new(ErrorKind::Connect, format!("SOCKS5 CONNECT write failed: {e}")))?;
    stream
        .flush()
        .await
        .map_err(|e| Error::new(ErrorKind::Connect, format!("SOCKS5 CONNECT flush failed: {e}")))?;

    let mut reply_hdr = [0u8; 4];
    stream
        .read_exact(&mut reply_hdr)
        .await
        .map_err(|e| Error::new(ErrorKind::Connect, format!("SOCKS5 CONNECT read failed: {e}")))?;
    if reply_hdr[0] != 0x05 {
        return Err(Error::new(
            ErrorKind::Connect,
            format!("SOCKS5 invalid version in reply: 0x{:02x}", reply_hdr[0]),
        ));
    }
    if reply_hdr[1] != 0x00 {
        let (kind, reason) = match reply_hdr[1] {
            0x01 => (ErrorKind::Connect, "general SOCKS server failure"),
            0x02 => (ErrorKind::Blocked, "connection not allowed by SOCKS5 ruleset"),
            0x03 => (ErrorKind::Connect, "network unreachable"),
            0x04 => (ErrorKind::Connect, "host unreachable"),
            0x05 => (ErrorKind::Connect, "connection refused"),
            0x06 => (ErrorKind::Timeout, "TTL expired"),
            0x07 => (ErrorKind::Unsupported, "command not supported"),
            0x08 => (ErrorKind::Unsupported, "address type not supported"),
            _ => (ErrorKind::Connect, "unknown SOCKS5 error"),
        };
        return Err(Error::new(
            kind,
            format!("SOCKS5 CONNECT to {target_host}:{target_port} failed: {reason} (0x{:02x})", reply_hdr[1]),
        ));
    }

    match reply_hdr[3] {
        0x01 => {
            let mut rest = [0u8; 6];
            stream.read_exact(&mut rest).await.map_err(|e| {
                Error::new(ErrorKind::Connect, format!("SOCKS5 reply IPv4 read failed: {e}"))
            })?;
        }
        0x04 => {
            let mut rest = [0u8; 18];
            stream.read_exact(&mut rest).await.map_err(|e| {
                Error::new(ErrorKind::Connect, format!("SOCKS5 reply IPv6 read failed: {e}"))
            })?;
        }
        0x03 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await.map_err(|e| {
                Error::new(ErrorKind::Connect, format!("SOCKS5 reply domain len failed: {e}"))
            })?;
            let mut rest = vec![0u8; len[0] as usize + 2];
            stream.read_exact(&mut rest).await.map_err(|e| {
                Error::new(ErrorKind::Connect, format!("SOCKS5 reply domain read failed: {e}"))
            })?;
        }
        other => {
            return Err(Error::new(
                ErrorKind::Connect,
                format!("SOCKS5 reply had invalid ATYP 0x{other:02x}"),
            ));
        }
    }

    Ok(())
}
