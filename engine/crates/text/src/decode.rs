//! Web font decoding (TTF, OTF, TTC/OTC, WOFF, WOFF2) and hostile-input validation.

use anvil_types::{Error, ErrorKind, Result};
use read_fonts::{FontRef, TableProvider};
use std::panic::{self, AssertUnwindSafe};

pub(crate) const MAX_RAW_FONT_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const MAX_DECOMPRESSED_FONT_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const MAX_COLLECTION_FACES: u32 = 256;
const MAX_SFNT_TABLES: u16 = 4096;

/// Decodes raw TTF, OTF, TTC/OTC, WOFF 1.0, or WOFF 2.0 bytes into validated SFNT bytes.
pub(crate) fn decode_web_font(data: Vec<u8>) -> Result<Vec<u8>> {
    if data.len() < 12 {
        return Err(Error::new(ErrorKind::Parse, "font data shorter than header"));
    }
    if data.len() > MAX_RAW_FONT_BYTES {
        return Err(Error::new(
            ErrorKind::Memory,
            "font data exceeds 64 MiB limit",
        ));
    }

    let magic = &data[0..4];
    let sfnt = match magic {
        b"wOFF" => decode_woff1(&data)?,
        b"wOF2" => decode_woff2(&data)?,
        b"\x00\x01\x00\x00" | b"OTTO" | b"true" | b"typ1" | b"ttcf" => data,
        _ => {
            return Err(Error::new(
                ErrorKind::Parse,
                "unrecognized font magic bytes",
            ));
        }
    };

    if sfnt.len() > MAX_DECOMPRESSED_FONT_BYTES {
        return Err(Error::new(
            ErrorKind::Memory,
            "decoded SFNT exceeds 64 MiB limit",
        ));
    }

    validate_sfnt(&sfnt, 0)?;
    Ok(sfnt)
}

fn read_be_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset + 2)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Validates WOFF 1.0 header bounds before decompression to stop allocation bombs.
fn decode_woff1(data: &[u8]) -> Result<Vec<u8>> {
    // WOFF 1.0 header is 44 bytes:
    // 0..4 signature, 4..8 flavor, 8..12 length, 12..14 numTables, 14..16 reserved, 16..20 totalSfntSize
    if data.len() < 44 {
        return Err(Error::new(ErrorKind::Parse, "truncated WOFF1 header"));
    }
    let length = read_be_u32(data, 8).unwrap_or(0) as usize;
    let num_tables = read_be_u16(data, 12).unwrap_or(0);
    let total_sfnt_size = read_be_u32(data, 16).unwrap_or(0) as usize;

    if length == 0 || length > data.len() {
        return Err(Error::new(ErrorKind::Parse, "invalid WOFF1 length"));
    }
    if num_tables == 0 || num_tables > MAX_SFNT_TABLES {
        return Err(Error::new(ErrorKind::Parse, "invalid WOFF1 table count"));
    }
    if !(12..=MAX_DECOMPRESSED_FONT_BYTES).contains(&total_sfnt_size) {
        return Err(Error::new(
            ErrorKind::Memory,
            "WOFF1 claimed SFNT size out of bounds",
        ));
    }

    // Check table directory fits inside buffer (20 bytes per entry).
    let dir_end = 44usize.saturating_add(num_tables as usize * 20);
    if dir_end > data.len() {
        return Err(Error::new(
            ErrorKind::Parse,
            "truncated WOFF1 table directory",
        ));
    }

    match panic::catch_unwind(AssertUnwindSafe(|| wuff::decompress_woff1(data))) {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(e)) => Err(Error::new(
            ErrorKind::Parse,
            format!("WOFF1 decode failed: {e:?}"),
        )),
        Err(_) => Err(Error::new(ErrorKind::Parse, "WOFF1 decoder panicked")),
    }
}

/// Validates WOFF 2.0 header bounds before decompression to stop allocation bombs.
fn decode_woff2(data: &[u8]) -> Result<Vec<u8>> {
    // WOFF 2.0 header is 48 bytes:
    // 0..4 signature, 4..8 flavor, 8..12 length, 12..14 numTables, 14..16 reserved,
    // 16..20 totalSfntSize, 20..24 totalCompressedSize
    if data.len() < 48 {
        return Err(Error::new(ErrorKind::Parse, "truncated WOFF2 header"));
    }
    let length = read_be_u32(data, 8).unwrap_or(0) as usize;
    let num_tables = read_be_u16(data, 12).unwrap_or(0);
    let total_sfnt_size = read_be_u32(data, 16).unwrap_or(0) as usize;
    let total_compressed_size = read_be_u32(data, 20).unwrap_or(0) as usize;

    if length == 0 || length > data.len() {
        return Err(Error::new(ErrorKind::Parse, "invalid WOFF2 length"));
    }
    if num_tables == 0 || num_tables > MAX_SFNT_TABLES {
        return Err(Error::new(ErrorKind::Parse, "invalid WOFF2 table count"));
    }
    if !(12..=MAX_DECOMPRESSED_FONT_BYTES).contains(&total_sfnt_size) {
        return Err(Error::new(
            ErrorKind::Memory,
            "WOFF2 claimed SFNT size out of bounds",
        ));
    }
    if total_compressed_size > data.len() {
        return Err(Error::new(
            ErrorKind::Parse,
            "WOFF2 compressed size exceeds buffer",
        ));
    }

    match panic::catch_unwind(AssertUnwindSafe(|| wuff::decompress_woff2(data))) {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(e)) => Err(Error::new(
            ErrorKind::Parse,
            format!("WOFF2 decode failed: {e:?}"),
        )),
        Err(_) => Err(Error::new(ErrorKind::Parse, "WOFF2 decoder panicked")),
    }
}

/// Returns how many faces an SFNT or TTC/OTC container declares, clamped for safety.
pub(crate) fn sfnt_face_count(data: &[u8]) -> u32 {
    if data.len() >= 12 && &data[0..4] == b"ttcf" {
        read_be_u32(data, 8)
            .unwrap_or(0)
            .clamp(1, MAX_COLLECTION_FACES)
    } else {
        1
    }
}

/// Verifies an SFNT face is structurally sound for both shaping (`read-fonts`/`harfrust`) and rasterizing (`swash`).
pub(crate) fn validate_sfnt(bytes: &[u8], face_index: u32) -> Result<()> {
    let check = panic::catch_unwind(AssertUnwindSafe(|| -> Result<()> {
        let font = FontRef::from_index(bytes, face_index)
            .map_err(|e| Error::new(ErrorKind::Parse, format!("invalid SFNT table: {e}")))?;

        let head = font
            .head()
            .map_err(|_| Error::new(ErrorKind::Parse, "missing or invalid head table"))?;
        let upem = head.units_per_em();
        if upem == 0 || upem > 16384 {
            return Err(Error::new(ErrorKind::Parse, "invalid units_per_em"));
        }

        let maxp = font
            .maxp()
            .map_err(|_| Error::new(ErrorKind::Parse, "missing or invalid maxp table"))?;
        if maxp.num_glyphs() == 0 {
            return Err(Error::new(ErrorKind::Parse, "font has zero glyphs"));
        }

        // Require hhea and cmap so shaping and fallback queries can work cleanly.
        let _ = font
            .hhea()
            .map_err(|_| Error::new(ErrorKind::Parse, "missing or invalid hhea table"))?;
        let cmap = font
            .cmap()
            .map_err(|_| Error::new(ErrorKind::Parse, "missing or invalid cmap table"))?;
        let _ = cmap.map_codepoint('A');

        // Confirm swash can also parse the face header and table directory.
        let swash_font = swash::FontRef::from_index(bytes, face_index as usize)
            .ok_or_else(|| Error::new(ErrorKind::Parse, "swash rejected SFNT face"))?;
        let _ = swash_font.charmap().map('A');

        // Confirm read_fonts::model::Font accepts it.
        let model = read_fonts::model::Font::new(bytes.to_vec(), face_index)
            .ok_or_else(|| Error::new(ErrorKind::Parse, "model::Font rejected SFNT face"))?;
        let _ = model.charmap().map_unicode('A');

        Ok(())
    }));

    match check {
        Ok(res) => res,
        Err(_) => Err(Error::new(ErrorKind::Parse, "font validation panicked")),
    }
}
