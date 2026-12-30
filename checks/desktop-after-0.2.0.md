# Desktop, the version after 0.2.0: eleven checks

One build for all of it, so it's installed once: main with the mood and genre tiles, the Search and Back fixes, and the smaller faults.

Testing only: no merge, push, tag, release or comment. A made-up library, volume 0, YouTube Music real, not signed in to anything. Put no signed links, logins or addresses in the report.

The build: Stash Test 0.2.0, branch test/desktop-after-0.2.0, commit 6e068e7, run 52813019055, artifact Stash-Test-windows (until Jan 13), SHA-256 of the installer ab959dd8986d5d7a3e33aa52f38772c4829813db7ab041919431b612fb453ab2.

It installs over the earlier Stash Test, so finish the six checks of test/desktop-0.2.0-two-fixes first. It doesn't have the two fixes that branch tries (issues 93 and 95): a YouTube song that stands still at 1:04 here is nothing new. It takes the place of commit 15e244d: checks 1 to 3 are its three desktop re-checks.

Before installing it: in the Stash Test that is there now, play a YouTube song and a library song with a cover from a search. Check 5 uses them.

**The smaller faults**

1. The mouse's Back button with the pointer beside the menu, for a song's menu and for a playlist's (its ⋯): the menu closes and the page stays, not scrolled. Back again leaves.
2. Alt+Left with a song's menu, a playlist's menu, Edit Home and the keys list open: each closes and the page stays. Alt+Left again goes back.
3. Search Ed Sheeran: "÷ (Deluxe)" and "- (Deluxe)" are both there. Go to album from a song of "- (Deluxe)" opens that one.

**Search and Back**

4. Click the search box, then press a recent search: its words are in the box, 5 of 5. Clear the box: the tiles are back. The same with the tiles switched off (Settings, Appearance).
5. Recent searches: the two songs played before the install have their covers. Play two more, restart: all have theirs, in the row and, with the tiles switched off, in the list.
6. The mood Focus: scroll down, open a playlist, Back: the page is where it was. Back again: Search is where it was. Forward: so is Focus.
7. The same from Home, from Library, Songs far down (an album, then Back), and after closing full-screen Now playing opened from the middle of a page.
8. Scroll down in a search's results, open an album, Back: the page lands there once the results are in. Again, and scroll yourself while they load: nothing pulls you away.
9. Settings: scroll down in one category, open another (it starts at its top), Back: where it was. A setting found with the settings search still opens at that setting.
10. With a song in the player bar, Tab through the tiles and through Home's cards: whatever has the ring is whole above the bar.
11. Library, Songs as a table, arrow down through 40 rows: the row stays above the player bar, and with 3 songs picked above their bar too. Clicking a half-hidden row doesn't move the list.

Report each as pass or fail, with what you saw.
