# Desktop 0.2.0 with two fixes: six checks

For 0.2.0 only: the YouTube songs that stand still at 1:04 (issue 93). The other fix (issue 95) is for Linux, and GitHub tested it there.

Testing only: no merge, push, tag, release or comment. Use a made-up library. Put no signed links, logins or addresses in the report.

This build installs over the earlier Stash Test, which has main's newer look. The answer for 0.2.0 is needed by Thursday noon, so these six may go first; for the eight re-checks of commit 15e244d, install that build again after.

The build: Stash Test 0.2.0, branch test/desktop-0.2.0-two-fixes, commit 0bd1bab, run 52804938563, artifact Stash-Test-windows (until Jan 13), SHA-256 7ea7dbe17115eda59a94b12291c655659d94855d112dc0ef21cbef3e1536b201.

1. In a checkout of that branch, on the real YouTube (it prints sizes and status numbers only):

   ```powershell
   $env:STASH_TRY_VIDEO="XDjB9E3YtUE"; cargo test -p stash-core --lib what_each_app_gives -- --ignored --nocapture
   ```

   Then with BE7vBk_zLA4. Copy the lines. What matters: VISIONOS cut two songs in the first run at 12:30 PM and none in the second. Does it cut them for some of the 8 new visitors here? And does IOS_PRODUCER ever say "went silent" or "ended early"?
2. In Stash Test, signed out of YouTube, with no other source on: play those two songs and dQw4w9WgXcQ from YouTube, each past 1:30. The sound goes on past 1:05. Note Opus or AAC, and how long each took to start.
3. In one of them, right after it starts, seek to 2:00, then back to 1:10: it plays from there both times.
4. Pause a YouTube song at about 0:20 for five minutes, then play on: it goes on from there, past 1:05.
5. Play five more songs from other sources you have in the test library, one after another: nothing is different from the released app.
6. %LOCALAPPDATA%\Stash Test\Played holds no .part file once nothing plays.

Report each as pass or fail, with what you saw.
