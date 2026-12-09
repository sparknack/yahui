//! The catalog protocol: model, transport and a validated per-machine state.

pub mod model;
pub mod state;
pub mod transport;

pub use model::*;
pub use state::{CatalogError, CatalogState, IntegrityError};
pub use transport::*;
