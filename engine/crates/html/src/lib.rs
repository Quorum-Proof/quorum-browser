//! HTML text to `Document` and back.

mod decode;
mod serialize;
mod sink;
mod xhtml;
pub use xhtml::parse_xhtml;

use anvil_dom::Document;
use anvil_types::NodeId;

/// Parses a whole page. Never fails: bad markup is repaired the way the HTML standard says.
pub fn parse_document(html: &str) -> Document {
    sink::parse_document_with_opts(html, true)
}

/// Parses a whole page with explicit control over the HTML scripting flag (affects `<noscript>`).
pub fn parse_document_with_scripting(html: &str, scripting_enabled: bool) -> Document {
    sink::parse_document_with_opts(html, scripting_enabled)
}

/// Parse a separate document into a detached root in the caller's arena.
/// Document parsing keeps form pointers, unlike innerHTML fragment parsing.
pub fn parse_detached_document(doc: &mut Document, html: &str, scripting: bool) -> (NodeId, bool) {
    let root = doc.create(anvil_dom::NodeData::Fragment);
    let quirks = sink::parse_into(doc, root, html, scripting);
    (root, quirks)
}

/// Parses for `innerHTML` in the context of `context` and returns a detached Fragment in `doc`.
pub fn parse_fragment(doc: &mut Document, html: &str, context: NodeId) -> NodeId {
    sink::parse_fragment_with_opts(doc, html, context, true)
}

/// Parses a fragment in `context` with explicit control over the HTML scripting flag.
pub fn parse_fragment_with_scripting(
    doc: &mut Document,
    html: &str,
    context: NodeId,
    scripting_enabled: bool,
) -> NodeId {
    sink::parse_fragment_with_opts(doc, html, context, scripting_enabled)
}

/// Serializes `node` (or its children when `include_self` is false) following the HTML standard.
pub fn serialize(doc: &Document, node: NodeId, include_self: bool) -> String {
    serialize_with_scripting(doc, node, include_self, true)
}

/// The scripting flag controls the raw-text exception for noscript.
pub fn serialize_with_scripting(doc: &Document, node: NodeId, include_self: bool, scripting: bool) -> String {
    serialize::serialize_node(doc, node, include_self, scripting)
}

/// Bytes to text, using a BOM, the Content-Type charset, `<meta charset>` in the first 1024 bytes,
/// and otherwise UTF-8 with a windows-1252 fallback.
pub fn decode(bytes: &[u8], content_type: Option<&str>) -> String {
    decode_with_encoding(bytes, content_type).0
}

/// Return the actual encoding selected by the decoder with the decoded text.
pub fn decode_with_encoding(bytes: &[u8], content_type: Option<&str>) -> (String, &'static str) {
    decode::decode_bytes(bytes, content_type)
}

/// Returns the WHATWG encoding name declared by a BOM or `<meta>` charset in the first 1024 bytes.
pub fn prescan_charset(bytes: &[u8]) -> Option<&'static str> {
    if let Some((enc, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return Some(enc.name());
    }
    decode::prescan_meta_charset(&bytes[..bytes.len().min(1024)]).map(|e| e.name())
}
