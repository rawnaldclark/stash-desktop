//! Stash's Tuning engine, the phone's, on the PC.
//!
//! Android retunes music with Signalsmith Stretch set up in one place (`stash_tuning_core.h`), eased by a glide and
//! guarded by a soft limiter. This crate is that: the same C++ (vendored byte for byte, see `cpp/README.md`) behind a
//! safe [`Stage`], plus Rust ports of Android's `TuningMath`, its 60 cents per second glide and its `SoftLimiter`,
//! put together as a [`Tuner`] (glide, then stage, then limiter: what Android runs when only Tuning is active).
//!
//! Built as a `cdylib` too (`stash_tuning.dll`, see `include/stash_tuning.h`): a patched libmpv loads that and calls
//! the same code through the C ABI in [`ffi`].
//!
//! Nothing here is wired into the player yet.

pub mod ffi;
mod limiter;
pub mod math;
mod stage;
mod tuner;

pub use limiter::SoftLimiter;
pub use stage::{Outcome, Stage};
pub use tuner::{GLIDE_CENTS_PER_SECOND, Tuner, retune};

/// The C ABI's version (`stash_tuning_version`): bumped when the contract changes.
pub const ABI_VERSION: i32 = 1;
