/**
 * The sidebar's two collapsible groups under "Your library": Playlists and Mixes. What goes in each, the covers that lead
 * each, and which of them are open (kept in this window's localStorage; both start shut).
 */
import type { LibraryItem, Playlist } from '../api';

export type GroupKey = 'playlists' | 'mixes';
export type GroupsOpen = Record<GroupKey, boolean>;
export const GROUPS_KEY = 'stash.sideGroups';

/** A mix is a playlist that follows something else (a followed mix, or a YouTube Music one): not one you made. */
export const isMix = (p: Pick<Playlist, 'followed' | 'followsTube' | 'rules'>): boolean => !p.rules && !!(p.followed || p.followsTube);

/** What was stored (`{"playlists":true}`) as open flags: anything unreadable or missing is shut. */
export function parseOpen(raw: string | null): GroupsOpen {
	const shut: GroupsOpen = { playlists: false, mixes: false };
	if (!raw) return shut;
	try {
		const v: unknown = JSON.parse(raw);
		if (v && typeof v === 'object') {
			const o = v as Record<string, unknown>;
			return { playlists: o.playlists === true, mixes: o.mixes === true };
		}
	} catch {
		/* a damaged value: shut */
	}
	return shut;
}

/** What is stored for the flags. */
export const serializeOpen = (o: GroupsOpen): string => JSON.stringify({ playlists: o.playlists, mixes: o.mixes });

/** Up to `n` songs with different covers, in playlist order: what a group's pile is drawn from. */
export function pileCovers(lists: readonly Pick<Playlist, 'items'>[], n = 3): LibraryItem[] {
	const seen = new Set<string>();
	const out: LibraryItem[] = [];
	for (const l of lists) {
		for (const i of l.items) {
			const u = i.artwork?.[0]?.url;
			if (!u || seen.has(u)) continue;
			seen.add(u);
			out.push(i);
			if (out.length === n) return out;
		}
	}
	return out;
}

/** "9 mixes". */
export const mixesWord = (n: number): string => (n === 1 ? '1 mix' : `${n} mixes`);
