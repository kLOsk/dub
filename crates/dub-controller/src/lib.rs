//! Controllers that stand in for the rig (PRD §5.6).
//!
//! Dub is played with turntables and an external mixer. A controller that
//! has wheels, faders and a sound card can take their place, for playing at
//! home without them: this crate turns what it says into the
//! [`DeskMove`](dub_engine::stand_in::DeskMove)s the engine's stand-in plays,
//! and what the stand-in shows into its lights.
//!
//! Buttons with a job in Dub itself (pads, SHIFT, the rest) are not here.
//! They are mapped like any controller's, in the app.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod flx2;

pub use flx2::Flx2;

/// Library version reported by the crate.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
