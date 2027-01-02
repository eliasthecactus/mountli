//! The engine of Mountli.
//!
//! Everything that can lose data lives here, and nothing in here knows which operating system it runs on. The desktop
//! app, the command line and the web client all talk to it through [`Engine::call`].

mod engine;
mod error;
mod examples;
mod language;
mod locations;
mod login;
mod model;
mod moving;
mod notice;
mod pace;
mod store;
pub mod system;
pub mod vault;

pub use engine::{Engine, asks_for_this_computer};
pub use error::{Error, Result};
pub use language::Language;
pub use model::*;
pub use notice::{Notice, Notices};

/// The identifier of the app on every system. The folder with the database carries this name.
pub const APP_ID: &str = "ch.benavo.mountli";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
