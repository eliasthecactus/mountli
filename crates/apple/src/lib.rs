//! Between Mountli and Apple's File Provider, which shows files in Finder and in the Files app.
//!
//! The system starts a small extension when it wants to know something, and ends it when it likes. On a Mac, the
//! extension asks the app, which is always there, over a socket in the folder that both share. So there is one place
//! that knows about changes, conflicts and the server. On an iPhone no app runs in the background. There the extension
//! opens the files itself and answers its own questions.

// UniFFI writes the functions that Swift calls, and those are always unsafe. By hand, only `network` is.
#![cfg_attr(feature = "swift", allow(unsafe_code))]

mod ask;
#[cfg(unix)]
mod client;
#[cfg(target_vendor = "apple")]
mod network;
#[cfg(unix)]
mod server;
#[cfg(feature = "swift")]
mod swift;

pub use ask::{Ask, Item, News, Question, Refusal, Reply, answer};
#[cfg(unix)]
pub use client::{Call, Desk};
#[cfg(target_vendor = "apple")]
pub use network::costly;
#[cfg(unix)]
pub use server::serve;

#[cfg(feature = "swift")]
uniffi::setup_scaffolding!();
