/**
 * Whether anyone can see this window. What moves only to be looked at waits while nobody can.
 *
 * `document.hidden` alone doesn't say it in the Windows app: its web view is kept awake while the window is minimized or in the tray
 * (a session hosted from here runs on this page's timers), and a page kept awake is never told it is hidden. The window tells it instead
 * (`tell_shown` in src-tauri/src/windows.rs): `__STASH_SHOWN__`, and a `stash-shown` event when that changes.
 */
class Shown {
	now = $state(true);
}
export const shown = new Shown();

if (typeof window !== 'undefined') {
	const read = () => (shown.now = !document.hidden && (window as Window & { __STASH_SHOWN__?: boolean }).__STASH_SHOWN__ !== false);
	read();
	document.addEventListener('visibilitychange', read);
	window.addEventListener('stash-shown', read);
}
