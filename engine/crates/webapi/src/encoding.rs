use anvil_types::*;
use encoding_rs::{Encoding, REPLACEMENT, UTF_16BE, UTF_16LE, UTF_8};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

pub const MAX_RANDOM_BYTES: usize = 65_536;

const B64_ENC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn random_bytes(len: usize) -> Result<Vec<u8>> {
    if len > MAX_RANDOM_BYTES {
        return Err(Error::new(
            ErrorKind::Memory,
            format!("QuotaExceededError: random_bytes limit is {MAX_RANDOM_BYTES} bytes"),
        ));
    }
    let mut buf = vec![0u8; len];
    if len > 0 {
        getrandom::getrandom(&mut buf)
            .map_err(|e| Error::new(ErrorKind::Io, format!("random_bytes failed: {e}")))?;
    }
    Ok(buf)
}

pub fn digest(alg: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    match alg.trim().to_ascii_uppercase().as_str() {
        "SHA-1" => Ok(Sha1::digest(bytes).to_vec()),
        "SHA-256" => Ok(Sha256::digest(bytes).to_vec()),
        "SHA-384" => Ok(Sha384::digest(bytes).to_vec()),
        "SHA-512" => Ok(Sha512::digest(bytes).to_vec()),
        _ => Err(Error::new(
            ErrorKind::Unsupported,
            format!("NotSupportedError: unsupported digest algorithm '{alg}'"),
        )),
    }
}

pub fn text_decode(bytes: &[u8], label: &str, fatal: bool, ignore_bom: bool) -> Result<String> {
    let enc = Encoding::for_label(label.trim().as_bytes()).ok_or_else(|| {
        Error::new(
            ErrorKind::Unsupported,
            format!("RangeError: unknown encoding '{label}'"),
        )
    })?;
    if enc == REPLACEMENT {
        return Err(Error::new(
            ErrorKind::Unsupported,
            format!("RangeError: unsupported replacement encoding '{label}'"),
        ));
    }

    let slice = if !ignore_bom {
        if enc == UTF_8 && bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            &bytes[3..]
        } else if (enc == UTF_16LE && bytes.starts_with(&[0xFF, 0xFE]))
            || (enc == UTF_16BE && bytes.starts_with(&[0xFE, 0xFF]))
        {
            &bytes[2..]
        } else {
            bytes
        }
    } else {
        bytes
    };

    if fatal {
        enc.decode_without_bom_handling_and_without_replacement(slice)
            .map(|cow| cow.into_owned())
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::Parse,
                    format!("TypeError: invalid byte sequence for {label}"),
                )
            })
    } else {
        let (cow, _) = enc.decode_without_bom_handling(slice);
        Ok(cow.into_owned())
    }
}

fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// WHATWG forgiving-base64 decode returning a Latin-1 string (one char per decoded byte).
pub fn atob(input: &str) -> Result<String> {
    let mut cleaned = Vec::with_capacity(input.len());
    for ch in input.chars() {
        let cp = ch as u32;
        if cp > 0xFF {
            return Err(Error::new(
                ErrorKind::Parse,
                "InvalidCharacterError: atob input contains non-Latin1 character",
            ));
        }
        let b = cp as u8;
        if matches!(b, b'\t' | b'\n' | 0x0C | b'\r' | b' ') {
            continue;
        }
        cleaned.push(b);
    }

    if cleaned.len() % 4 == 0 {
        if cleaned.ends_with(b"==") {
            cleaned.truncate(cleaned.len() - 2);
        } else if cleaned.ends_with(b"=") {
            cleaned.truncate(cleaned.len() - 1);
        }
    }
    if cleaned.len() % 4 == 1 {
        return Err(Error::new(
            ErrorKind::Parse,
            "InvalidCharacterError: invalid base64 length",
        ));
    }

    let mut out = String::with_capacity((cleaned.len() * 3) / 4);
    let (chunks, rem) = cleaned.as_chunks::<4>();
    for chunk in chunks {
        let a = b64_val(chunk[0]);
        let b = b64_val(chunk[1]);
        let c = b64_val(chunk[2]);
        let d = b64_val(chunk[3]);
        let (Some(a), Some(b), Some(c), Some(d)) = (a, b, c, d) else {
            return Err(Error::new(
                ErrorKind::Parse,
                "InvalidCharacterError: invalid base64 character",
            ));
        };
        let n = ((a as u32) << 18) | ((b as u32) << 12) | ((c as u32) << 6) | (d as u32);
        out.push(char::from(((n >> 16) & 0xFF) as u8));
        out.push(char::from(((n >> 8) & 0xFF) as u8));
        out.push(char::from((n & 0xFF) as u8));
    }

    match rem.len() {
        0 => {}
        2 => {
            let (Some(a), Some(b)) = (b64_val(rem[0]), b64_val(rem[1])) else {
                return Err(Error::new(
                    ErrorKind::Parse,
                    "InvalidCharacterError: invalid base64 character",
                ));
            };
            let n = ((a as u32) << 6) | (b as u32);
            out.push(char::from(((n >> 4) & 0xFF) as u8));
        }
        3 => {
            let (Some(a), Some(b), Some(c)) = (b64_val(rem[0]), b64_val(rem[1]), b64_val(rem[2]))
            else {
                return Err(Error::new(
                    ErrorKind::Parse,
                    "InvalidCharacterError: invalid base64 character",
                ));
            };
            let n = ((a as u32) << 12) | ((b as u32) << 6) | (c as u32);
            out.push(char::from(((n >> 10) & 0xFF) as u8));
            out.push(char::from(((n >> 2) & 0xFF) as u8));
        }
        _ => unreachable!(),
    }

    Ok(out)
}

/// WHATWG btoa: encodes a Latin-1 string to padded standard base64.
pub fn btoa(input: &str) -> Result<String> {
    let mut bytes = Vec::with_capacity(input.len());
    for ch in input.chars() {
        let cp = ch as u32;
        if cp > 0xFF {
            return Err(Error::new(
                ErrorKind::Parse,
                "InvalidCharacterError: btoa input contains character outside Latin1 range",
            ));
        }
        bytes.push(cp as u8);
    }

    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    let (chunks, rem) = bytes.as_chunks::<3>();
    for chunk in chunks {
        let n = ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8) | (chunk[2] as u32);
        out.push(B64_ENC[((n >> 18) & 63) as usize] as char);
        out.push(B64_ENC[((n >> 12) & 63) as usize] as char);
        out.push(B64_ENC[((n >> 6) & 63) as usize] as char);
        out.push(B64_ENC[(n & 63) as usize] as char);
    }
    match rem {
        [] => {}
        [a] => {
            let n = (*a as u32) << 16;
            out.push(B64_ENC[((n >> 18) & 63) as usize] as char);
            out.push(B64_ENC[((n >> 12) & 63) as usize] as char);
            out.push('=');
            out.push('=');
        }
        [a, b] => {
            let n = ((*a as u32) << 16) | ((*b as u32) << 8);
            out.push(B64_ENC[((n >> 18) & 63) as usize] as char);
            out.push(B64_ENC[((n >> 12) & 63) as usize] as char);
            out.push(B64_ENC[((n >> 6) & 63) as usize] as char);
            out.push('=');
        }
        _ => unreachable!(),
    }
    Ok(out)
}
