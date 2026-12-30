//! The music catalog that a server can hold in one read-only file.

mod asked;
mod files;
mod known;
pub mod manifest;
mod rank;
mod reader;
mod rows;
pub mod schema;
mod search;
mod spelling;
#[cfg(test)]
mod tests;

pub use reader::{LocalCatalog, OpenError};
pub use search::Found;
