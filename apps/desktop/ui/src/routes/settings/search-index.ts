// What Settings search knows: every setting as one entry (name, a line about it, words people would type) and the element it
// leads to. Kept beside the settings themselves: index.test.ts reads the pages and fails when an entry's `target` is no longer
// an id in them, so a renamed or removed row cannot leave a dead result behind.

export type Cat = 'stash' | 'general' | 'phone' | 'sound' | 'playback' | 'sources' | 'library' | 'scrobbling' | 'shortcuts' | 'appearance' | 'about';
/** What an entry needs before it is shown: the same conditions the page uses to draw the row at all. */
export type Need = 'online' | 'accounts' | 'signedIn' | 'sound' | 'outputs' | 'tuning' | 'radio' | 'shortcuts' | 'room' | 'window' | 'discord';
export type Ctx = Record<Need, boolean>;
export type Entry = { cat: Cat; label: string; desc: string; keywords: string[]; /** The id of the row (or its name) on the category's page. */ target: string; needs?: Need[] };

export const CAT_NAMES: Record<Cat, string> = {
	stash: 'Your Stash',
	general: 'General',
	phone: 'Your phone',
	sound: 'Sound',
	playback: 'Playback',
	sources: 'Sources',
	library: 'Library',
	scrobbling: 'Scrobbling',
	shortcuts: 'Shortcuts',
	appearance: 'Appearance',
	about: 'About'
};

/** `target` 'set-title' is the category's own heading (+page.svelte). */
export const ENTRIES: Entry[] = [
	{ cat: 'stash', label: 'Your Stash', desc: 'Your account: sign in, and your music follows you', keywords: ['account', 'sign in', 'login', 'log in', 'profile', 'sync', 'cloud', 'username'], target: 'set-title', needs: ['accounts'] },
	{ cat: 'stash', label: 'Devices', desc: 'The phones, computers and browsers signed in to your Stash', keywords: ['sign out', 'remove', 'rename', 'this computer', 'phones'], target: 'st-devices', needs: ['accounts', 'signedIn'] },
	{ cat: 'stash', label: 'Add a device', desc: 'Sign in on another phone or computer', keywords: ['new device', 'another phone', 'link'], target: 'st-add', needs: ['accounts', 'signedIn'] },
	{ cat: 'stash', label: 'Share my listening', desc: 'Lets Stash read what you play, for your history and recommendations', keywords: ['privacy', 'record', 'history', 'recommendations', 'tracking', 'stats', 'private'], target: 'st-share', needs: ['accounts', 'signedIn'] },
	{ cat: 'stash', label: 'Change password', desc: 'Other devices stay signed in', keywords: ['security', 'passcode', 'reset'], target: 'st-pw', needs: ['accounts', 'signedIn'] },
	{ cat: 'stash', label: 'Recovery code', desc: 'The code that gets you back in if you forget your password', keywords: ['forgot password', 'lost', 'backup code', 'security'], target: 'st-rec', needs: ['accounts', 'signedIn'] },
	{ cat: 'stash', label: 'Sign out everywhere', desc: 'If someone else knows your password', keywords: ['log out', 'logout', 'security', 'all devices'], target: 'st-all', needs: ['accounts', 'signedIn'] },

	{ cat: 'general', label: 'How Stash runs', desc: 'Streaming and your own files, or your own files only', keywords: ['mode', 'local files only', 'local', 'streaming', 'internet', 'online', 'accounts', 'choose'], target: 'how-l' },
	{ cat: 'general', label: 'Community on Home', desc: 'Show who is live and what people posted on Home', keywords: ['community', 'sessions', 'live', 'playlists', 'posts', 'home', 'shelf', 'hide', 'turn off'], target: 'cm-l', needs: ['online'] },

	{ cat: 'phone', label: 'Use your phone as the remote', desc: 'Pair your phone to play here, add to the queue and control what plays', keywords: ['pair', 'link', 'qr', 'qr code', 'remote control', 'android', 'connect'], target: 'phone-remote', needs: ['online'] },

	{ cat: 'sound', label: 'Output', desc: 'Where the sound goes: speakers, headphones, a DAC', keywords: ['device', 'speakers', 'headphones', 'audio output', 'dac', 'playback device', 'sound card'], target: 'out-pick', needs: ['sound', 'outputs'] },
	{ cat: 'sound', label: 'Even out volume', desc: 'Keeps songs at about the same loudness', keywords: ['replaygain', 'replay gain', 'normalize', 'normalise', 'loudness', 'leveling', 'volume', 'quiet', 'loud'], target: 'rg-l', needs: ['sound'] },
	{ cat: 'sound', label: 'Tuning', desc: 'Play a little lower or higher in pitch, at the same speed', keywords: ['432', '432hz', '440', 'pitch', 'hz', 'a4', 'frequency', 'detune'], target: 'tune-l', needs: ['sound', 'tuning'] },
	{ cat: 'sound', label: 'Equalizer', desc: 'Ten bands, looks, Bass and Treble', keywords: ['eq', 'bass', 'treble', 'tone', 'presets', 'looks', '10 band', 'ten band', 'graphic', 'compare', 'boost', 'frequency', 'sound quality'], target: 'eq-l', needs: ['sound'] },
	{ cat: 'sound', label: 'Headphone correction', desc: 'A correction curve for your headphones, from AutoEq', keywords: ['autoeq', 'apo', 'equalizer apo', 'headphones', 'frequency response', 'profile', 'curve', 'import', 'export', 'filters'], target: 'corr-l', needs: ['sound'] },
	{ cat: 'sound', label: 'Exclusive mode', desc: 'Bit-perfect output; other apps go silent', keywords: ['bit perfect', 'bit-perfect', 'wasapi', 'asio', 'audiophile', 'lossless', 'hi-res', 'hires', 'dedicated'], target: 'ex-l', needs: ['sound'] },

	{ cat: 'playback', label: 'Autoplay', desc: 'Plays similar songs when the queue ends', keywords: ['radio', 'endless', 'keep playing', 'queue ends', 'continue', 'similar'], target: 'ap-l' },
	{ cat: 'playback', label: 'Similar music', desc: 'Last.fm suggestions for radio and autoplay', keywords: ['last.fm', 'lastfm', 'radio', 'recommendations', 'suggestions', 'discover'], target: 'lfm-l', needs: ['radio'] },
	{ cat: 'playback', label: 'Find lyrics online', desc: 'From LRCLIB when a song has none', keywords: ['lrclib', 'lyrics', 'synced lyrics', 'words', 'karaoke'], target: 'lrc-l' },
	{ cat: 'playback', label: 'Not played', desc: 'Songs you told Stash never to play', keywords: ['blocked', 'block', 'ban', 'hide', 'skip', 'never play', 'dislike', 'excluded'], target: 'not-played' },

	{ cat: 'sources', label: 'Add-ons', desc: 'Where Stash finds songs it does not have: install, update, and the order they are searched in', keywords: ['sources', 'plugins', 'extensions', 'tidal', 'lossless', 'install', 'update', 'search order'], target: 'addons', needs: ['online'] },
	{ cat: 'sources', label: 'YouTube Music', desc: 'Sign in to bring in your YouTube Music library', keywords: ['yt', 'youtube', 'google', 'sign in', 'ytm', 'library import'], target: 'youtube', needs: ['online'] },
	{ cat: 'sources', label: 'Mornye extensions', desc: 'Extra sources that run inside Stash', keywords: ['plugins', 'add-ons', 'extensions', 'scripts'], target: 'mornye', needs: ['online'] },

	{ cat: 'library', label: 'Music folders', desc: 'The folders Stash reads your music from', keywords: ['add folder', 'directory', 'scan', 'rescan', 'files', 'import music', 'path', 'location'], target: 'folders-l' },
	{ cat: 'library', label: 'Missing tags', desc: 'Look up the album, year, track number and genre of files that do not say', keywords: ['metadata', 'fill in', 'id3', 'tags', 'genre', 'year', 'album art', 'cover art', 'fix'], target: 'tags-l' },
	{ cat: 'library', label: 'Offline mode', desc: 'Only play what is on this computer', keywords: ['no internet', 'airplane', 'downloaded', 'local', 'stop streaming', 'data'], target: 'off-l' },
	{ cat: 'library', label: 'Keep songs you play', desc: 'Saves streamed songs for offline play', keywords: ['cache', 'storage', 'disk space', 'clear', 'downloads', 'kept songs', 'space'], target: 'kp-l', needs: ['room'] },
	{ cat: 'library', label: 'Transfer library', desc: 'Likes, playlists and plays, across devices', keywords: ['export', 'import', 'backup', 'restore', 'move', 'migrate', 'save library', 'new computer'], target: 'xfer-l' },
	{ cat: 'library', label: 'Import a playlist', desc: 'M3U files from other players', keywords: ['m3u', 'm3u8', 'playlist file', 'winamp', 'foobar', 'bring in'], target: 'm3u-l' },

	{ cat: 'scrobbling', label: 'Scrobbling', desc: 'Send what you play to Last.fm or ListenBrainz', keywords: ['last.fm', 'lastfm', 'listenbrainz', 'scrobble', 'history', 'connect', 'plays', 'stats'], target: 'set-title', needs: ['online'] },
	{ cat: 'scrobbling', label: 'Show what I’m playing on Discord', desc: 'Your Discord profile shows the song while it plays', keywords: ['discord', 'rich presence', 'rpc', 'status', 'activity', 'profile', 'listening to', 'friends', 'share'], target: 'dc-l', needs: ['online', 'discord'] },

	{ cat: 'shortcuts', label: 'Global shortcuts', desc: 'Keys that work even when Stash is in the background', keywords: ['hotkeys', 'keyboard', 'media keys', 'keybindings', 'keys', 'shortcut', 'play pause', 'next', 'previous'], target: 'sk-l', needs: ['shortcuts'] },

	{ cat: 'appearance', label: 'Theme', desc: 'Dark, light, or following your system', keywords: ['dark mode', 'light mode', 'automatic', 'system', 'color', 'colour', 'night', 'appearance', 'look'], target: 'th-l' },
	{ cat: 'appearance', label: 'Pure black', desc: 'For OLED screens', keywords: ['oled', 'amoled', 'black', 'dark', 'background', 'true black'], target: 'bk-l' },
	{ cat: 'appearance', label: 'Home layout', desc: 'Put Home’s sections in the order you like, or hide them', keywords: ['home', 'sections', 'shelves', 'order', 'reorder', 'rearrange', 'move', 'hide', 'customize', 'customise', 'edit home'], target: 'hl-l' },
	{ cat: 'appearance', label: 'Moods & genres in Search', desc: 'Tiles to browse before you type', keywords: ['moods', 'moments', 'genres', 'browse', 'tiles', 'search page', 'focus', 'categories'], target: 'mg-l', needs: ['online'] },
	{ cat: 'appearance', label: 'Keep playing when closed', desc: 'Stash stays in the tray', keywords: ['tray', 'background', 'close', 'minimize', 'minimise', 'exit', 'quit', 'system tray', 'notification area'], target: 'tray-l', needs: ['window'] },

	{ cat: 'about', label: 'From Stash', desc: 'Announcements from Stash', keywords: ['announcements', 'news', 'updates', 'notices', 'messages', 'bandcamp'], target: 'from-stash' },
	{ cat: 'about', label: 'Supporters', desc: 'The people who keep Stash going, and a way to support it on Ko-fi', keywords: ['ko-fi', 'kofi', 'support', 'donate', 'donation', 'tip', 'tip jar', 'thanks', 'sponsor'], target: 'supporters' },
	{ cat: 'about', label: 'Version', desc: 'Which version of Stash this is', keywords: ['about', 'update', 'build', 'release', 'number'], target: 'set-title' }
];

/** The entries this window shows: all of an entry's needs met. */
export const shown = (ctx: Ctx, entries: Entry[] = ENTRIES) => entries.filter((e) => (e.needs ?? []).every((n) => ctx[n]));

const plain = (s: string) =>
	s
		.toLowerCase()
		.normalize('NFD')
		.replace(/\p{M}/gu, '')
		.replace(/[’']/g, '');
const words = (s: string) => plain(s).split(/[^a-z0-9.]+/).filter(Boolean);

/** How well one query word fits an entry: a name's word it starts (or holds), a keyword it starts (or holds), the line under it. */
function fitWord(e: Entry, w: string): number {
	const name = plain(e.label);
	const nameWords = words(e.label);
	if (nameWords.includes(w)) return 10;
	if (nameWords.some((x) => x.startsWith(w))) return 8;
	if (name.includes(w)) return 5;
	const keys = e.keywords.map(plain);
	if (keys.includes(w)) return 7;
	if (keys.some((k) => k.split(/[^a-z0-9.]+/).some((x) => x.startsWith(w)))) return 6;
	if (keys.some((k) => k.includes(w))) return 3;
	const desc = words(e.desc);
	if (desc.some((x) => x.startsWith(w))) return 2;
	if (plain(e.desc).includes(w)) return 1;
	return 0;
}
/** The entries every word of `q` fits, best first (the order above breaks ties). An empty query finds nothing. */
export function search(q: string, entries: Entry[]): Entry[] {
	const ws = words(q);
	if (!ws.length) return [];
	return entries
		.map((e, i) => {
			let score = 0;
			for (const w of ws) {
				const s = fitWord(e, w);
				if (!s) return null;
				score += s;
			}
			return { e, score, i };
		})
		.filter((x): x is { e: Entry; score: number; i: number } => !!x)
		.sort((a, b) => b.score - a.score || a.i - b.i)
		.map((x) => x.e);
}
/** The address of an entry: its category, then the row (the page scrolls to it and marks it). */
export const hrefOf = (e: Entry) => `/settings?c=${e.cat}#${e.target}`;
