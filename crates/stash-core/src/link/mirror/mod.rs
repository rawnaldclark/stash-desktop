//! The mirror's rules (stash-player `docs/sync-v1.md` §5 to §7, §11.6): likes, plays and playlists kept alike between this
//! computer and every device of a Stash account. Pure ports of the web player's `src/lib/sync/` rules, each passing its vector
//! file under `tests/fixtures/`.
//!
//! - [`clock`]: the hybrid logical clock and the server-time offset (`clock.ts`).
//! - [`song`]: a Song on the wire, read and written exactly as the web does (`wire.ts`, `backup.ts`).
//! - [`wire`]: the settings, batch and snapshot documents (`mirror-wire.ts`).
//! - [`view`]: the space as read from the log (`mirror-view.ts`).
//! - [`merge`]: likes, plays and playlists merges, and the hashes (`merge.ts`, `hash.ts`).
//! - [`first`]: the first merge's counts, names and wait (`first-merge.ts`).
//! - [`covers`]: playlist covers (sync-v1 §12: the records, their merge, the decision, the JPEG check; `mirror-covers.ts`).
//! - [`library`]: the library as the mirror reads and writes it.
//! - [`engine`]: the run: pull, apply, join, push, compact.
//! - [`record`]: what the mirror keeps, in the library file.

pub mod clock;
pub mod covers;
pub mod engine;
pub mod first;
pub mod library;
pub mod merge;
pub mod record;
pub mod song;
pub mod view;
pub mod wire;
