//! HTML parsing (HTML Standard §13.2).
//!
//! A subset: enough structure for well-formed documents. Not implemented yet,
//! and tracked as separate work: the adoption agency algorithm, table and
//! select insertion modes, foster parenting, templates, foreign content, the
//! full named character reference table, and encoding detection.

mod tokenizer;
mod tree_builder;

use crate::dom::Document;

/// Parses a document from the bytes of a response. The encoding is assumed to be UTF-8.
pub(crate) fn parse(bytes: &[u8]) -> Document {
    tree_builder::build(tokenizer::Tokenizer::new(&String::from_utf8_lossy(bytes)))
}
