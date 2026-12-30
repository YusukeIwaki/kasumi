//! HTML parsing (HTML Standard §13.2).
//!
//! A subset. Not implemented: foster parenting of misplaced table content, the
//! select insertion modes beyond option handling, templates, foreign content
//! (SVG, MathML), frameset, `document.write`, and encoding detection.

mod named_references;
mod tokenizer;
mod tree_builder;

use crate::dom::Document;

/// Parses a document from the bytes of a response. The encoding is assumed to be UTF-8.
pub(crate) fn parse(bytes: &[u8]) -> Document {
    tree_builder::build(tokenizer::Tokenizer::new(&String::from_utf8_lossy(bytes)))
}
