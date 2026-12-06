/**
 * The artist page's words and choices (from the web player's artist page, the blueprint the owner named on 12-02), kept apart
 * from the markup so they are tested alone: the audience line, what the hero shows, the placeholder's letters, the bio's
 * paragraphs.
 */
import type { Artwork } from '../../api';
import type { ArtistAlbum } from '../../sources/contract';

const compact = (n: number) => new Intl.NumberFormat('en', { notation: 'compact', maximumSignificantDigits: 3 }).format(n);

/**
 * The audience in the page's words: YouTube's "monthly audience" is its monthly listeners, so it says so; other wording is kept;
 * a bare count is "N listeners". Never a subscriber count (the owner's rule, as the app's and the web's: follows, not listeners).
 */
export function audienceWords(text?: string, count?: number): string {
	const t = text?.trim();
	if (t && /subscriber/i.test(t)) return '';
	if (t) return t.replace(/\bmonthly audience\b/i, 'monthly listeners');
	return count ? `${compact(count)} ${count === 1 ? 'listener' : 'listeners'}` : '';
}

/** The line under the name, naming whose number it is ("65.9M monthly listeners · YouTube"), so it is never read as Spotify's. */
export function audienceLine(text: string | undefined, platform: string | undefined): string {
	const w = audienceWords(text);
	return w && platform ? `${w} · ${platform}` : w;
}

/** What the hero shows: the banner; else the album covers side by side (three or more); else the photo, blurred; else a colour. */
export type HeroArt = { kind: 'banner'; art: Artwork[] } | { kind: 'covers'; covers: Artwork[][] } | { kind: 'photo'; art: Artwork[] } | { kind: 'none' };
export function heroOf(banner: Artwork[] | undefined, albums: ArtistAlbum[], photo: Artwork[] | undefined): HeroArt {
	if (banner?.length) return { kind: 'banner', art: banner };
	const covers = albums.map((a) => a.artwork).filter((x): x is Artwork[] => !!x?.length);
	if (covers.length >= 3) return { kind: 'covers', covers: covers.slice(0, 6) };
	if (photo?.length) return { kind: 'photo', art: photo };
	return { kind: 'none' };
}

/** "Big Name" -> "BN": the placeholder's letters for an artist with no picture. */
export const initials = (name: string) =>
	name
		.split(/\s+/)
		.filter((w) => /\p{L}/u.test(w))
		.slice(0, 2)
		.map((w) => w.match(/\p{L}/u)![0]!.toUpperCase())
		.join('');

/** The bio as paragraphs. */
export const paragraphs = (text: string): string[] =>
	text
		.split(/\n\s*\n/)
		.map((p) => p.trim())
		.filter(Boolean);

/** A credit already a sentence ("From Wikipedia (…) under Creative Commons …") is shown as written; a name gets "From ". */
export const creditIsSentence = (credit: string): boolean => /^\s*from\s/i.test(credit) || credit.trim().length > 60;
