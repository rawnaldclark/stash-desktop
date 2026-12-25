/**
 * The order of Home's sections and the hidden ones, as this browser keeps them (the app's Home layout, HomeSectionsPreference.kt).
 * Pure: what the sections are is each caller's own (sections.ts), so a list that changes between builds never breaks a kept one.
 */
export type HomeLayout<K extends string = string> = {
	/** Every section, in the order Home shows them (a hidden one keeps its place). */
	order: readonly K[];
	/** The ones Home leaves out. */
	hidden: readonly K[];
};

const strings = (x: unknown): string[] => (Array.isArray(x) ? x.filter((k): k is string => typeof k === 'string') : []);

/**
 * A kept order over the sections there are now (`known`, in the default order): one this build doesn't have is dropped, one kept
 * before the build had it goes right after the section it follows by default (first, when it has none). So a layout kept long ago
 * never hides a section that is new, nor leaves it at the bottom of a Home of twenty shelves.
 */
export function resolveOrder<K extends string>(saved: unknown, known: readonly K[]): K[] {
	const out = [...new Set(strings(saved))].filter((k): k is K => (known as readonly string[]).includes(k));
	known.forEach((k, i) => {
		if (out.includes(k)) return;
		const after = i ? out.indexOf(known[i - 1]!) : -1;
		out.splice(after + 1, 0, k);
	});
	return out;
}

/** The layout kept as `raw` (JSON), or the default one when there is none or it can't be read. */
export function readLayout<K extends string>(raw: string | null, known: readonly K[]): HomeLayout<K> {
	let kept: { order?: unknown; hidden?: unknown } = {};
	try {
		kept = (JSON.parse(raw ?? '{}') as typeof kept | null) ?? {};
	} catch {
		/* not ours, or cut short: the default */
	}
	const hidden = strings(kept.hidden);
	return { order: resolveOrder(kept.order, known), hidden: known.filter((k) => hidden.includes(k)) };
}

/** One section moved to another place in the order. */
export function moved<K extends string>(l: HomeLayout<K>, from: number, to: number): HomeLayout<K> {
	const order = [...l.order];
	const [k] = order.splice(from, 1);
	if (k === undefined) return l;
	order.splice(to, 0, k);
	return { ...l, order };
}

/** A section shown or hidden, where it is. */
export function shown<K extends string>(l: HomeLayout<K>, key: K, on: boolean): HomeLayout<K> {
	const rest = l.hidden.filter((k) => k !== key);
	return { ...l, hidden: on ? rest : [...rest, key] };
}

/** Whether it is the default: every section in its place, none hidden. */
export const isDefault = <K extends string>(l: HomeLayout<K>, known: readonly K[]): boolean => !l.hidden.length && l.order.every((k, i) => k === known[i]);
