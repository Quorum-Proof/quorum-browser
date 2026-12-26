use anvil_types::{Error, ErrorKind, Result};
use http_body_util::BodyExt;
use std::io::{Cursor, Read};

/// Read a Hyper response body while strictly bounding collected wire bytes.
pub async fn read_body_limited(
    mut body: hyper::body::Incoming,
    wire_limit: usize,
) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(frame_res) = body.frame().await {
        let frame = frame_res.map_err(classify_body_error)?;
        if let Some(chunk) = frame.data_ref() {
            if out.len().saturating_add(chunk.len()) > wire_limit {
                return Err(Error::new(
                    ErrorKind::Memory,
                    format!("response body exceeded max_body limit of {wire_limit} bytes"),
                ));
            }
            out.extend_from_slice(chunk);
        }
    }
    Ok(out)
}

fn classify_body_error(err: hyper::Error) -> Error {
    let msg = err.to_string();
    if err.is_incomplete_message() {
        return Error::new(
            ErrorKind::Http,
            format!("truncated HTTP response body (incomplete message): {msg}"),
        );
    }
    if err.is_body_write_aborted() || err.is_closed() || err.is_canceled() {
        return Error::new(ErrorKind::Io, format!("connection closed mid-body: {msg}"));
    }
    if err.is_timeout() {
        return Error::new(ErrorKind::Timeout, format!("body read timed out: {msg}"));
    }
    if err.is_parse() || err.is_parse_status() {
        return Error::new(ErrorKind::Http, format!("HTTP framing error in body: {msg}"));
    }
    Error::new(ErrorKind::Io, format!("error reading response body: {msg}"))
}

pub fn parse_content_encodings(headers: &[(String, String)]) -> Vec<String> {
    let mut encodings = Vec::new();
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("content-encoding") {
            for token in v.split(',') {
                let t = token.trim().to_ascii_lowercase();
                if !t.is_empty() && t != "identity" {
                    encodings.push(t);
                }
            }
        }
    }
    encodings
}

const MAX_ENCODING_LAYERS: usize = 5;
const MAX_ZSTD_WINDOW_LOG: u32 = 25; // 32 MiB cap against hostile zstd frame headers

/// Decompresses `Content-Encoding` layers in reverse order (per RFC 9110),
/// enforcing `max_unpacked` at every layer so decompression bombs stop immediately.
pub fn decode_body(
    raw: Vec<u8>,
    encodings: &[String],
    max_unpacked: usize,
) -> Result<Vec<u8>> {
    if encodings.len() > MAX_ENCODING_LAYERS {
        return Err(Error::new(
            ErrorKind::Http,
            format!(
                "too many Content-Encoding layers ({}, max {MAX_ENCODING_LAYERS})",
                encodings.len()
            ),
        ));
    }
    if encodings.is_empty() || raw.is_empty() {
        if raw.len() > max_unpacked {
            return Err(Error::new(
                ErrorKind::Memory,
                format!("response body exceeded max_body limit of {max_unpacked} bytes"),
            ));
        }
        return Ok(raw);
    }

    let mut current = raw;
    for enc in encodings.iter().rev() {
        current = match enc.as_str() {
            "gzip" | "x-gzip" => {
                let decoder = flate2::read::MultiGzDecoder::new(Cursor::new(current));
                read_bounded(decoder, max_unpacked, "gzip")?
            }
            "deflate" => decode_deflate(&current, max_unpacked)?,
            "br" => {
                let decoder = brotli_decompressor::Decompressor::new(Cursor::new(current), 16 * 1024);
                read_bounded(decoder, max_unpacked, "brotli")?
            }
            "zstd" => {
                let mut decoder =
                    zstd::stream::read::Decoder::new(Cursor::new(current)).map_err(|e| {
                        Error::new(ErrorKind::Http, format!("invalid zstd stream header: {e}"))
                    })?;
                let _ = decoder.window_log_max(MAX_ZSTD_WINDOW_LOG);
                read_bounded(decoder, max_unpacked, "zstd")?
            }
            other => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    format!("unsupported Content-Encoding: {other}"),
                ));
            }
        };
    }
    Ok(current)
}

fn decode_deflate(raw: &[u8], max_unpacked: usize) -> Result<Vec<u8>> {
    // RFC 9110 specifies zlib-wrapped deflate (RFC 1950), but many servers send raw deflate (RFC 1951).
    let zlib_res = read_bounded(
        flate2::read::ZlibDecoder::new(Cursor::new(raw)),
        max_unpacked,
        "deflate",
    );
    match zlib_res {
        Ok(bytes) => Ok(bytes),
        Err(err) if err.kind == ErrorKind::Memory => Err(err),
        Err(_) => read_bounded(
            flate2::read::DeflateDecoder::new(Cursor::new(raw)),
            max_unpacked,
            "deflate",
        ),
    }
}

fn read_bounded<R: Read>(mut reader: R, max_unpacked: usize, label: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => return Ok(out),
            Ok(n) => {
                if out.len().saturating_add(n) > max_unpacked {
                    return Err(Error::new(
                        ErrorKind::Memory,
                        format!(
                            "decompressed {label} body exceeded max_body limit of {max_unpacked} bytes"
                        ),
                    ));
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(Error::new(
                    ErrorKind::Http,
                    format!("failed to decompress {label} response body: {e}"),
                ));
            }
        }
    }
}
