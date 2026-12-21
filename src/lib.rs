//! Safe Rust port of Martin Mitáš's [MD4C](https://github.com/mity/md4c)
//! CommonMark/Markdown parser.
//!
//! `#![forbid(unsafe_code)]`, no dependencies. The parser and HTML renderer
//! reproduce MD4C byte-for-byte (verified against the vendored C sources in
//! `upstream/` by the differential test suite).
//!
//! # Quick start
//!
//! ```
//! let html = md4c_rs::to_html(b"Hello *world*", md4c_rs::MD_DIALECT_COMMONMARK, 0).unwrap();
//! assert_eq!(html, b"<p>Hello <em>world</em></p>\n");
//! ```

#![forbid(unsafe_code)]

mod entity;
mod html;
mod parser;
mod types;
mod unicode;

pub use types::*;

use html::HtmlRenderer;

/// Parse Markdown `text` with the given parser flags, delivering events to
/// `visitor` (mirrors `md_parse`).
///
/// Returns `Ok(())` on success, or `Err(MdError::Aborted(value))` when a
/// visitor callback returns a non-zero `value`. The `OutOfMemory` variant is
/// never produced by the safe Rust port (allocation failure aborts the
/// process rather than returning), and the parser never panics on any input.
pub fn parse(text: &[u8], flags: u32, visitor: &mut dyn MdParser) -> Result<(), MdError> {
    match parser::md_parse(text, flags, visitor) {
        0 => Ok(()),
        value => Err(MdError::Aborted(value)),
    }
}

/// Render Markdown `input` to an HTML string (mirrors `md_html`).
///
/// The built-in renderer callbacks never abort, so in practice this always
/// returns `Ok`, but the `Result` keeps the error domain aligned with the C
/// `md_html` return value.
pub fn to_html(input: &[u8], parser_flags: u32, renderer_flags: u32) -> Result<Vec<u8>, MdError> {
    let mut renderer = HtmlRenderer::new(renderer_flags);

    let mut input = input;
    if renderer_flags & MD_HTML_FLAG_SKIP_UTF8_BOM != 0 {
        const BOM: &[u8] = b"\xef\xbb\xbf";
        if input.len() >= BOM.len() && &input[..BOM.len()] == BOM {
            input = &input[BOM.len()..];
        }
    }

    match parser::md_parse(input, parser_flags, &mut renderer) {
        0 => Ok(renderer.into_output()),
        value => Err(MdError::Aborted(value)),
    }
}

/// Look up a named HTML entity (including the leading `&` and trailing `;`).
pub fn entity_lookup(name: &[u8]) -> Option<(u32, u32)> {
    entity::entity_lookup(name)
}
