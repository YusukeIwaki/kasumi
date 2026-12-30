//! HTML parsing (HTML Standard §13.2).
//!
//! A subset. Not implemented: foster parenting of misplaced table content, the
//! select insertion modes beyond option handling, templates, foreign content
//! (SVG, MathML), frameset, `document.write`, and encoding detection.

mod named_references;
mod tokenizer;
mod tree_builder;

pub(crate) mod serialize;

pub(crate) use tree_builder::{Parser, parse_body_fragment};
