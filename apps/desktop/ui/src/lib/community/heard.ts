/**
 * This computer's "heard" marks: the posts it has played for 30 s from the post, which it may vote on. A mark is kept here first, at
 * once, which is what wakes the post's vote; then it is sent (`PUT /api/community/posts/{id}/heard`), once per post: `waiting` is true
 * until the service has it. The service also says `heard` on a read that carried the key, but only for what it has been told, so these
 * marks come first.
 *
 * Kept in the window's own store (`LS`, passed in as `kv` so this file stays free of the app) as one JSON value. A value that isn't
 * JSON reads as no marks, and the next write replaces it. A mark goes after HEARD_KEEP_MS: a post lives 90 days and a removed one a day
 * more (the web player's own constant still says 30, which is stale). Ported from the web player's `src/lib/community/heard.ts`.
 */
import { isPostId } from './rules';

/** One mark: when it was made (epoch ms), and whether the service still has to be told. */
export type HeardMark = { at: number; waiting: boolean };
export type HeardBook = Record<string, HeardMark>;

export const HEARD_STORAGE_KEY = 'stash.community.heard';
/** 91 days: a post's 90, and a day more. */
export const HEARD_KEEP_MS = 91 * 24 * 3_600_000;

/** The part of `LS` this uses. */
export type KeyValue = { get(k: string): string | null; set(k: string, v: string): void; del(k: string): void };

/** Only well-formed marks, none older than HEARD_KEEP_MS. */
export function cleanHeard(v: unknown, now: number): HeardBook {
	const out: HeardBook = {};
	if (!v || typeof v !== 'object' || Array.isArray(v)) return out;
	for (const [id, m] of Object.entries(v as Record<string, unknown>)) {
		const o = m as Partial<HeardMark> | null;
		if (!isPostId(id) || !o || typeof o.at !== 'number' || !Number.isSafeInteger(o.at) || o.at < 0 || typeof o.waiting !== 'boolean') continue;
		if (now - o.at > HEARD_KEEP_MS) continue;
		out[id] = { at: o.at, waiting: o.waiting };
	}
	return out;
}

export interface HeardStore {
	/** The marks kept, none older than HEARD_KEEP_MS before `now`. */
	read(now: number): HeardBook;
	write(b: HeardBook): void;
	clear(): void;
}

export function createHeardStore(kv: KeyValue): HeardStore {
	return {
		read(now) {
			const raw = kv.get(HEARD_STORAGE_KEY);
			if (!raw) return {};
			try {
				return cleanHeard(JSON.parse(raw), now);
			} catch {
				return {};
			}
		},
		write: (b) => kv.set(HEARD_STORAGE_KEY, JSON.stringify(b)),
		clear: () => kv.del(HEARD_STORAGE_KEY)
	};
}

/** In memory only (tests). */
export function memoryKeyValue(): KeyValue {
	const m = new Map<string, string>();
	return { get: (k) => m.get(k) ?? null, set: (k, v) => void m.set(k, v), del: (k) => void m.delete(k) };
}
