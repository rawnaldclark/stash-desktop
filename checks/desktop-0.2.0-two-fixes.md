# Second look at 0.2.0 with the two fixes

The six checks passed on 0bd1bab. Then one part of the YouTube fix was taken out (a10be64): when YouTube cut a song, Stash asked again as a new visitor and gave up the visitor id it had. Now it keeps that id and goes on to the next of YouTube's apps, as 0.1.3 does. Nothing else changed, so only this is left to look at.

Testing only: no merge, push, tag, release or comment. Use a made-up library. Put no signed links, logins, addresses or visitor ids in the report.

The build: Stash Test 0.2.0, branch test/desktop-0.2.0-two-fixes, commit 8c62f09, run 52817434736, artifact Stash-Test-windows (until Jan 13), SHA-256 of the installer 27f5cae148c035aecf4503ea2bd90079e5a9ea6742c6c815e46931119fb53892. It installs over the last one.

Use songs that this library hasn't played yet, because a song that was played whole comes from its kept copy.

1. Signed out of YouTube, with no other source on: one song that plays in Opus (dQw4w9WgXcQ did), past 1:30.
2. Right after it, one that plays in AAC (XDjB9E3YtUE or BE7vBk_zLA4, if they aren't Opus this time), past 1:30.
3. Then another one in Opus: the AAC song before it didn't turn the next songs into AAC.
4. The visitor id stays the same: close Stash Test, read the setting `youtube.visitor` in its library.db before check 1 and after check 3, and compare the two. Say only "same" or "changed".

Report each as pass or fail, with what you saw.
