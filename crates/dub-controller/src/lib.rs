//! Controllers that stand in for the rig (PRD §5.6).
//!
//! Dub is played with turntables and an external mixer. A controller that
//! has wheels and faders can take their place, for playing at home without
//! them: this crate turns what it says into the
//! [`DeskMove`](dub_engine::stand_in::DeskMove)s the engine's stand-in plays,
//! and what the stand-in shows into its lights.
//!
//! Which of its controls is which part is its [`Map`]. The DDJ-FLX2 comes
//! with one; any other is asked, a part at a time ([`Lesson`]). Buttons with a
//! job in Dub itself (pads, SHIFT, the rest) are not here. They are mapped in
//! the app.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod flx2;
pub mod lesson;
pub mod map;
pub mod unit;

pub use lesson::Lesson;
pub use map::{Job, Kind, Map, Part};
pub use unit::Unit;

/// Library version reported by the crate.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
