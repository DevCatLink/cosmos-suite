//! Cosmos Notes without a window: what a document is, how it's edited, ink, and the file formats.
//! No Windows calls, so everything here is tested on any PC. Lengths are points (1/72 inch).

pub mod docx;
pub mod edit;
pub mod file;
pub mod ink;
pub mod model;
pub mod proof;
pub mod shape;
pub mod text;

pub use edit::{Pos, Sel};
pub use model::*;
