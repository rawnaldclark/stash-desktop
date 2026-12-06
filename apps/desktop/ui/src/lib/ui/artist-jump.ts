/**
 * "Go to artist" for a song that came as its words only (a session's song is its title and artist: no page ids travel with it).
 * The name is looked up when it is asked for: the search's artist whose name is the credit's (or its first name: "A, B & C"
 * goes to A). No such artist, or no answer in time: null, and the caller searches for the name instead.
 */
import type { BrowseLink } from '../identity';

type Artist = { sourceId: string; id: string; name: string };
/**
 * What a search answers, as far as this needs it: its artists, and the top card, which holds the artist whose name was typed
 * when YouTube Music puts that artist first (the artists row then lists only the others: Radiohead's row is Thom Yorke...).
 */
type Found = { artists?: Artist[]; topPick?: { kind: string; artist?: Artist } };

/** How long a click waits for the lookup before it settles for the search page. */
export const ARTIST_WAIT_MS = 4_000;

const norm = (s: string) =>
	s
		.normalize('NFKD')
		.replace(/[̀-ͯ]/g, '')
		.toLowerCase()
		.replace(/\s+/g, ' ')
		.trim();

/** The first artist a credit names: "Besomorph, N3wport & Nito-Onna" is Besomorph. */
export function primaryArtist(credit: string): string {
	const first = credit.split(/\s*(?:,|&|;|\bfeat\.?|\bft\.?|\bfeaturing\b|\bx\b|\bwith\b)\s*/i)[0]?.trim();
	return first || credit.trim();
}

export async function artistPage(credit: string, search: (q: string) => Promise<Found>, waitMs = ARTIST_WAIT_MS): Promise<BrowseLink | null> {
	const whole = credit.trim();
	if (!whole) return null;
	const first = primaryArtist(whole);
	const late = new Promise<null>((r) => setTimeout(() => r(null), waitMs));
	const look = async (q: string): Promise<BrowseLink | null> => {
		try {
			const r = await search(q);
			const top = r.topPick?.kind === 'artist' && r.topPick.artist ? [r.topPick.artist] : [];
			const hit = [...top, ...(r.artists ?? [])].find((a) => norm(a.name) === norm(q));
			return hit ? { sourceId: hit.sourceId, id: hit.id } : null;
		} catch {
			return null;
		}
	};
	// The credit as written first (one artist, or a name with a comma in it: "Tyler, The Creator"), then its first name.
	const found = look(whole).then((l) => l ?? (norm(first) !== norm(whole) ? look(first) : null));
	return Promise.race([found, late]);
}
