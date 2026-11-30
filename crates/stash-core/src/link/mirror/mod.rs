//! The mirror's rules (stash-player `docs/sync-v1.md` §5 to §7, §11.6): likes, plays and playlists kept alike between this
//! computer and every device of a Stash account. Pure ports of the web player's `src/lib/sync/` rules, each passing its vector
//! file under `tests/fixtures/`.
//!
//! - [`clock`]: the hybrid logical clock and the server-time offset.

pub mod clock;
