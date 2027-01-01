//! vinux-core: the hardware-aware engine behind vinux.
//!
//! Everything here is read-only. A [`Host`] is a view of one machine (the real
//! one, or a captured tree in tests), the [`Catalog`] holds one recipe per
//! headset, and [`doctor::run`] turns both into a [`doctor::Report`].

pub mod caps;
pub mod check;
pub mod controllers;
pub mod doctor;
pub mod elf;
pub mod fix;
#[cfg(any(test, feature = "fixture"))]
pub mod fixture;
pub mod host;
pub mod live;
pub mod recipe;
pub mod render;
pub mod run;
pub mod system;
pub mod tools;
pub mod usb;
pub mod wayvr;

pub use host::Host;
pub use recipe::{Catalog, Recipe};
