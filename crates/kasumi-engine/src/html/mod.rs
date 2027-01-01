//! HTML parsing (HTML Standard §13.2).
//!
//! A subset. Not implemented: frameset, `document.write`, and scripts in SVG
//! (they are parsed but not run).

mod foreign;
mod named_references;
mod tokenizer;
mod tree_builder;

pub(crate) mod serialize;

pub(crate) use tree_builder::{Parser, Paused, parse_body_fragment};
