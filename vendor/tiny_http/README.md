# tiny_http 0.12.0, with one line changed

The HTTP server library Stash's core answers its window, the engine and phones with, as published on crates.io
([source](https://github.com/tiny-http/tiny-http), MIT or Apache-2.0), but for one line in `src/util/task_pool.rs`.

The library gives each connection one of its threads for as long as the connection is open. A new connection went to
a waiting thread whenever one was counted as waiting, also when an earlier connection had just been given to that very
thread. Of two connections that arrived together, the second was then left alone until some other connection closed.
The window and the engine keep their connections open, so that could take long: a song did not start, a picture stayed
empty. A waiting thread now counts only when no connection is already waiting for it; otherwise there is a new thread.

`crates/stashd/tests/connections.rs` checks it. The newest source of the library (its last release is from October
2022) still has the old line; should a later release have this put right, this folder and the `[patch.crates-io]` entry
in the main `Cargo.toml` can go.
