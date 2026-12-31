/**
 * Reactive views of the APIs for components (runes-friendly), plus the UI's own state (panel, toast, menu).
 * Components read `S.v` (PlayerState), `L.likes` etc.; they never touch audio or storage.
 */
import { fromStore, get } from 'svelte/store';
import { blockedNow as blockedNowStore, blockedOf, library, likedKept as likedKeptStore, mode as modeStore, offline as offlineStore, player, sources as sourcesApi } from '../app';
import { artUrl, keptArt } from '../core';
import { LIB_REF, songIndex } from '../identity';
import { hearted } from '../desktop/liked-origins';
import type { Counts, Descriptor, FollowedArtist, HistoryEntry, LibraryItem, NewRelease, Playlist, PlaylistFolder, SourceStatus } from '../api';
import type { IconName } from './icons';
import type { PlayerState } from '../api';
import type { AccountView } from '../account/account-client';
import { clampQueue, clampSide, fit, readWidth } from './widths';

/**
 * The player state, with the position split from the rest. A fresh state object is published about four times a second while a
 * song plays (only `positionMs` differs); if every reader of `S.v` re-ran on each, a few ms of main thread a second would go to
 * re-deriving things that did not change. `rest` is replaced only when something other than the position changed; `pos` is its own signal.
 */
let rest = $state.raw<PlayerState>(get(player.state));
let pos = $state(rest.positionMs);
function sameButPosition(a: PlayerState, b: PlayerState): boolean {
	for (const k of Object.keys(b) as (keyof PlayerState)[]) if (k !== 'positionMs' && a[k] !== b[k]) return false;
	return Object.keys(a).length === Object.keys(b).length;
}
player.state.subscribe((v) => {
	pos = v.positionMs;
	if (!sameButPosition(rest, v)) rest = v;
});
const view = new Proxy({} as PlayerState, {
	get: (_t, k) => (k === 'positionMs' ? pos : rest[k as keyof PlayerState]),
	has: (_t, k) => k in rest,
	ownKeys: () => Reflect.ownKeys(rest),
	getOwnPropertyDescriptor: (_t, k) => ({ value: k === 'positionMs' ? pos : rest[k as keyof PlayerState], enumerable: true, configurable: true })
});
export const S = {
	get v(): PlayerState {
		return view;
	}
};

const likes = fromStore<LibraryItem[]>(library.likes);
const playlists = fromStore<Playlist[]>(library.playlists);
const folders = fromStore<PlaylistFolder[]>(library.folders);
const history = fromStore<HistoryEntry[]>(library.history);
const followed = fromStore<FollowedArtist[]>(library.followed);
const releases = fromStore<NewRelease[]>(library.releases);
const counts = fromStore<Counts | null>(library.counts);
const loaded = fromStore<boolean>(library.loaded);
const changed = fromStore<number>(library.changed);
const sources = fromStore<SourceStatus[]>(sourcesApi.status);
const offlineNow = fromStore<boolean>(offlineStore);
const modeNow = fromStore(modeStore);
const likedKeptNow = fromStore<boolean>(likedKeptStore);
const blockedNow = fromStore(blockedNowStore);

class Lib {
	get likes() {
		return likes.current;
	}
	get playlists() {
		return playlists.current;
	}
	/** The playlist folders, in their order. */
	get folders() {
		return folders.current;
	}
	/** The liked songs are kept on this computer. */
	get likedKept() {
		return likedKeptNow.current;
	}
	/** Whether, and how, the listener chose not to play a song ("song", "artist"). */
	blockedOf(item: LibraryItem): 'song' | 'artist' | undefined {
		return blockedOf(item, blockedNow.current);
	}
	get history() {
		return history.current;
	}
	/** The artists the listener follows, by name. */
	get followed() {
		return followed.current;
	}
	/** Records by followed artists that came out lately, the newest first. */
	get releases() {
		return releases.current;
	}
	/** The followed artists, by source and id ("youtube:UC…"). */
	followedKeys = $derived(new Set(followed.current.map((a) => `${a.source}:${a.id}`)));
	isFollowed(sourceId: string, id: string) {
		return this.followedKeys.has(`${sourceId}:${id}`);
	}
	/** Follows the artist, or stops; the toast says which. */
	async toggleFollow(sourceId: string, id: string, name: string, art?: string | null) {
		const was = this.isFollowed(sourceId, id);
		try {
			if (was) await library.unfollowArtist(sourceId, id);
			else await library.followArtist(sourceId, id, name, art);
		} catch {
			return; // said already
		}
		ui.toast(was ? `Stopped following ${name}` : `Following ${name}`);
	}
	/** How much the library holds; null until the core has answered. */
	get counts() {
		return counts.current;
	}
	/** The likes, the playlists and the history have been read once. */
	get loaded() {
		return loaded.current;
	}
	/** Goes up when the library changed under the lists (an import, a scan). */
	get changed() {
		return changed.current;
	}
	/** The listener's add-ons, in the order they are asked. */
	get sources() {
		return sources.current;
	}
	/** The hearted rows of the library: a song of the library is hearted by its row (the same song can be there as two files).
	 * The heart is the Stash like alone: a like made only on a service (Spotify's Liked Songs) is listed in the likes, not hearted. */
	likedRows = $derived(new Set(likes.current.filter(hearted).map((i) => i.refs[LIB_REF])));
	/** The hearted likes by `sameSong`, for a song that is no row of the library (an add-on's track): hearted when the same song is. */
	likedIndex = $derived(songIndex(likes.current.filter(hearted).map((i) => [i, true] as const)));
	isLiked(d: Descriptor & { key?: string; refs?: Record<string, string> }) {
		const row = d.refs?.[LIB_REF];
		return row !== undefined ? this.likedRows.has(row) : this.likedIndex.has(d);
	}
	toggleLike(item: LibraryItem) {
		return this.isLiked(item) ? library.unlike(item) : library.like(item);
	}
}
export const L = new Lib();

/** `group`: the menu is for a set of songs (a Home album card): queue, playlist and like act on all of them, `item` (the first) names the artist and album. */
export type MenuState = { x: number; y: number; item: LibraryItem; group?: LibraryItem[]; queueIndex?: number; queueLength?: number; /** Up next: the place of the song playing (-1: none), for Move up. */ queuePlaying?: number; playlistId?: string; playlistIndex?: number; playlistLength?: number; /** On Library › Downloads: the song is saved, or on its way. */ download?: 'saved' | 'waiting'; anchor?: HTMLElement | null; /** The songs are the ones the listener picked in a list (Ctrl or Shift+click): their places in it. */ picks?: number[]; /** Songs picked on Library › Downloads: the ones saved, and the ones still on the way. */ downloads?: { saved: LibraryItem[]; waiting: LibraryItem[] }; /** Opens on "Add to playlist" at once. */ view?: 'playlists'; /** Opens above the point (from the bar along the bottom). */ up?: boolean };

/** One entry of a menu of choices. `checked`: one of a set (the folder a playlist is in). `ask`: asks for a name in place,
 * and `make`s with it. */
export type Choice = {
	icon: IconName;
	label: string;
	run?: () => void;
	checked?: boolean;
	danger?: boolean;
	ask?: { value?: string; placeholder: string; submit: string; make: (name: string) => void };
	/** A heading over this entry: it starts a part of the menu ("View as"). */
	head?: string;
};
/** A menu of choices (a playlist's, a folder's): `label` names it for a screen reader, `title` heads it, `note` says more under it.
 * `asks`: it is a question whose answer can't be taken back, so a press right after it opened answers nothing (`settle.svelte.ts`). */
export type ChoicesState = { x: number; y: number; label: string; title?: string; note?: string; asks?: boolean; choices: Choice[]; anchor?: HTMLElement | null; up?: boolean };

const LS = {
	get(k: string): string | null {
		try {
			return localStorage.getItem(k);
		} catch {
			return null;
		}
	},
	set(k: string, v: string) {
		try {
			localStorage.setItem(k, v);
		} catch {
			/* private mode: fine */
		}
	},
	del(k: string) {
		try {
			localStorage.removeItem(k);
		} catch {
			/* private mode: fine */
		}
	}
};
export { LS };

class UIState {
	/** Window size in px (set by the shell's ResizeObserver; the shell is the whole viewport). */
	w = $state(typeof window === 'undefined' ? 1200 : window.innerWidth);
	h = $state(typeof window === 'undefined' ? 800 : window.innerHeight);
	panelOpen = $state(true);
	/** The listener folded the sidebar to its icons (kept on this computer). Under 1100 px it is always folded. */
	sideFolded = $state(LS.get('stash.sideFolded') === '1');
	foldSide(folded: boolean) {
		this.sideFolded = folded;
		LS.set('stash.sideFolded', folded ? '1' : '0');
	}
	/** The widths the listener dragged the sidebar and the queue panel to (kept on this computer); null: the default. */
	sideW = $state<number | null>(readWidth(LS.get('stash.sideW'), clampSide));
	queueW = $state<number | null>(readWidth(LS.get('stash.queueW'), clampQueue));
	setSideW(w: number | null) {
		this.sideW = w;
		if (w === null) LS.del('stash.sideW');
		else LS.set('stash.sideW', String(w));
	}
	setQueueW(w: number | null) {
		this.queueW = w;
		if (w === null) LS.del('stash.queueW');
		else LS.set('stash.queueW', String(w));
	}
	/** The widths in use now (the shell's --sw and --qw): what was dragged to, less what this window has no room for. */
	get cols() {
		return fit({ w: this.w, sideW: this.sideW, queueW: this.queueW, folded: this.sideFolded, small: this.size === 'm', panelOpen: this.panelOpen });
	}
	/** The command palette (Ctrl+K) is open. */
	palette = $state(false);
	/** The list of keyboard shortcuts (`?`) is open. */
	keys = $state(false);
	/** The smart playlist editor is open: on a new one (`id` null), or on the playlist `id`. */
	smart = $state<{ id: string | null } | null>(null);
	/** Fill in missing tags is open. */
	filling = $state(false);
	/** Edit tags is open on these library rows. */
	editing = $state<{ ids: number[] } | null>(null);
	/**
	 * The question before songs are deleted for good is open: about these library rows, or everything by an artist.
	 * `title`: the one song's name, or the artist's. `then`: called once they are gone, with how many went.
	 */
	deleting = $state<{ what: { ids: number[] } | { artist: number }; title: string; then?: (removed: number) => void } | null>(null);
	/** The Post to Community dialog is open (lib/community/PostDialog.svelte; composer.svelte.ts holds what it shows). */
	posting = $state(false);
	/** The Home layout sheet is open (home/HomeLayoutSheet.svelte). */
	layout = $state(false);
	/** The desktop has no lyrics yet, so the panel opens on Up next unless the listener chose Lyrics. */
	panelTab = $state<'lyrics' | 'next' | 'room'>(LS.get('stash.panelTab') === 'lyrics' ? 'lyrics' : 'next');
	/** Tuned in to a session, or just out of one (lib/sessions/): the side panel has its Room tab (the room, or why it ended). */
	room = $state(false);
	/** This window hosts a session (lib/sessions/): its station's name, for the player bar's LIVE line. */
	hosting = $state<string | null>(null);
	/** On the Now playing route (the big lyrics). */
	np = $state(false);
	/** The Up next sheet (Now playing below 900 px). */
	sheet = $state(false);
	reduced = $state(false);
	/** The system's colour scheme (the layout keeps it current). */
	systemLight = $state(false);
	/** Settings > Appearance's theme, as app.html's head script put it on <html> (Settings changes both through theme.ts). */
	theme = $state<'system' | 'dark' | 'light'>((typeof document === 'undefined' ? undefined : (document.documentElement.dataset.theme as 'dark' | 'light')) ?? 'system');
	/** Light is showing (picked, or the system's when following it). */
	get light() {
		return this.theme === 'light' || (this.theme === 'system' && this.systemLight);
	}
	toastText = $state<string | null>(null);
	/** A button on the message, when there is something to do about it. */
	toastAction = $state<{ label: string; run: () => void } | null>(null);
	menu = $state<MenuState | null>(null);
	/** The menu of choices open (a playlist's, a folder's), if any. One menu at a time: the song menu closes it. */
	choices = $state.raw<ChoicesState | null>(null);
	/** The text in the header search box (shared with the Search page). */
	q = $state('');
	/** Stash accounts, as the core last said (lib/account/live.svelte.ts reads it): null until read; `available` false in a
	 *  build without them. The Stash name in it is for the account page and the sign-in only. */
	account = $state.raw<AccountView | null>(null);
	/** The whole-window sign-in (lib/account/AccountFlow.svelte), and the step it opens at; null: closed. */
	accountFlow = $state<'start' | 'create' | 'signin' | 'password' | 'likes' | null>(null);
	/** Your Stash and the header's pill are shown: the build has accounts, and Stash isn't on the listener's own files only. */
	get accounts() {
		return !!this.account?.available && !this.local;
	}
	/** Stash is offline: only what is on this computer plays (Settings › Your library, Ctrl+K, the header's chip). */
	/** How Stash runs: undefined until the core has said, null when the listener has not chosen yet. */
	get mode() {
		return modeNow.current;
	}
	/** Stash runs on the listener's own music files only: nothing that needs the internet is shown. */
	get local() {
		return modeNow.current === 'local';
	}
	get offline() {
		return offlineNow.current;
	}
	private toastTimer: ReturnType<typeof setTimeout> | undefined;

	/** The desktop has two sizes: L, and M (the rail) for every window under 1100 px. */
	get size(): 'm' | 'l' {
		return this.w < 1100 ? 'm' : 'l';
	}
	get twoCol() {
		return this.w >= 900;
	}
	/** Up next opens as a bottom sheet instead of docking. */
	get sheetMode() {
		return this.np && this.w < 900;
	}
	toggleNext() {
		if (this.sheetMode) this.sheet = !this.sheet;
		else this.toggleTab('next');
	}
	setTab(t: 'lyrics' | 'next' | 'room') {
		this.panelTab = t;
		this.panelOpen = true;
		// The Room tab lasts as long as the session: the next start opens on Lyrics or Up next.
		if (t !== 'room') LS.set('stash.panelTab', t);
	}
	toggleTab(t: 'lyrics' | 'next' | 'room') {
		if (this.panelOpen && this.panelTab === t) this.panelOpen = false;
		else this.setTab(t);
	}
	toast(text: string, action: { label: string; run: () => void } | null = null, ms = action ? 7000 : 3800) {
		this.toastText = text;
		this.toastAction = action;
		clearTimeout(this.toastTimer);
		// A message with something to do stays longer.
		this.toastTimer = setTimeout(() => {
			this.toastText = null;
			this.toastAction = null;
		}, ms);
	}
	/** What was under way (`toastWhile`) is over: its message goes. */
	waited: () => void = () => {};
	/** Says `text` until `waited` is called, or something else is said; for long enough to read when it's over at once. */
	toastWhile(text: string, atLeastMs = 700) {
		this.toast(text, null, 60_000);
		const [mine, since] = [this.toastTimer, Date.now()];
		this.waited = () => {
			if (this.toastText && this.toastTimer === mine) this.toast(text, null, Math.max(0, since + atLeastMs - Date.now()));
		};
	}
	openMenu(m: MenuState) {
		this.choices = null;
		this.menu = m;
	}
	openChoices(c: ChoicesState) {
		this.menu = null;
		this.choices = c;
	}
	closeMenu() {
		this.menu = null;
	}
}
export const ui = new UIState();

/**
 * Recent searches (UI-only convenience, kept in this window; at most 10, newest first): a typed query, and a song you played
 * from search.
 */
export type RecentEntry = { kind: 'query'; q: string } | { kind: 'song'; item: LibraryItem };

export const RECENT_MAX = 10;
const RECENT_KEY = 'stash.recent2';

export const recentId = (e: RecentEntry): string => (e.kind === 'query' ? `q:${e.q.toLowerCase()}` : `s:${e.item.key}`);

const str = (v: unknown, max = 300): v is string => typeof v === 'string' && v.length > 0 && v.length <= max;

/** A song with its picture's address turned by `to`; without a picture when there is none left. */
function withArt(item: LibraryItem, to: (url: string) => string | undefined): LibraryItem {
	const art = Array.isArray(item.artwork) ? item.artwork[0] : undefined;
	const url = str(art?.url, 4000) ? to(art.url) : undefined;
	return { ...item, artwork: url ? [{ ...art, url }] : undefined };
}

function readRecent(): RecentEntry[] {
	try {
		const v = JSON.parse(LS.get(RECENT_KEY) ?? '[]');
		if (!Array.isArray(v)) return [];
		const out: RecentEntry[] = [];
		for (const e of v) {
			if (typeof e !== 'object' || e === null) continue;
			if (e.kind === 'query' && str(e.q)) out.push({ kind: 'query', q: e.q });
			else if (e.kind === 'song' && e.item && str(e.item.key) && str(e.item.title) && str(e.item.artist) && typeof e.item.refs === 'object' && e.item.refs) out.push({ kind: 'song', item: withArt(e.item, (url) => artUrl(keptArt(url))) });
		}
		return out.slice(0, RECENT_MAX);
	} catch {
		return [];
	}
}
export const loadRecent = (): RecentEntry[] => readRecent();

function writeRecent(list: RecentEntry[]) {
	const kept = list.slice(0, RECENT_MAX).map((e): RecentEntry => (e.kind === 'song' ? { kind: 'song', item: withArt(e.item, keptArt) } : e));
	LS.set(RECENT_KEY, JSON.stringify(kept));
}
function pushRecent(e: RecentEntry) {
	writeRecent([e, ...readRecent().filter((x) => recentId(x) !== recentId(e))]);
}
export function saveRecent(q: string) {
	const t = q.trim();
	if (!t) return;
	// Search runs as you type, so "ric" then "rick ast" then "rick astley" all answer. One typing session is one entry: a new query
	// that continues (or backs up) the newest entry replaces it instead of piling prefixes into the list.
	const list = readRecent();
	const head = list[0];
	const a = t.toLowerCase();
	const b = head?.kind === 'query' ? head.q.toLowerCase() : null;
	const rest = b !== null && b !== a && (a.startsWith(b) || b.startsWith(a)) ? list.slice(1) : list;
	writeRecent([{ kind: 'query', q: t }, ...rest.filter((x) => recentId(x) !== `q:${a}`)]);
}
export function saveRecentSong(item: LibraryItem) {
	// Kept small: one picture (`withArt`), by an address the next start can open too.
	pushRecent({ kind: 'song', item });
}
export function removeRecent(e: RecentEntry) {
	writeRecent(readRecent().filter((x) => recentId(x) !== recentId(e)));
}
export function clearRecent() {
	writeRecent([]);
}
