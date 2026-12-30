import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { edgeSpeed, EDGE, keptIn, MAX_SPEED, nearest, sitsAt, stepper, targetIndex } from './reorder';
import shell from '../styles/shell.css?raw';

// Rows 60 px high starting at 0: midpoints 30, 90, 150, 210, 270.
const mids = [30, 90, 150, 210, 270];

describe('targetIndex', () => {
	it('stays put until the centre passes a neighbour midpoint', () => {
		expect(targetIndex(mids, 1, 90)).toBe(1);
		expect(targetIndex(mids, 1, 95)).toBe(1);
		expect(targetIndex(mids, 1, 151)).toBe(2);
		expect(targetIndex(mids, 1, 29)).toBe(0);
	});
	it('moves several rows at once and clamps at the ends', () => {
		expect(targetIndex(mids, 0, 215)).toBe(3);
		expect(targetIndex(mids, 0, 5000)).toBe(4);
		expect(targetIndex(mids, 4, -5000)).toBe(0);
		expect(targetIndex(mids, 3, 91)).toBe(2);
	});
	it('a one-row list never moves', () => {
		expect(targetIndex([30], 0, 500)).toBe(0);
	});
});

describe('sitsAt (a list that draws only the rows that show)', () => {
	const all = (at: number[]) => at.map((_, k) => sitsAt(at, k));
	it('is each row’s own place while the held row shows', () => {
		expect(all([40, 41, 42, 43])).toEqual([40, 41, 42, 43]);
		expect(all([0, 1])).toEqual([0, 1]);
		expect(all([7])).toEqual([7]);
	});
	it('is next to the rows that show for a held row the list has scrolled away from', () => {
		expect(all([5, 1986, 1987, 1988])).toEqual([1985, 1986, 1987, 1988]);
		expect(all([0, 1, 2, 1500])).toEqual([0, 1, 2, 3]);
	});
});

describe('edgeSpeed', () => {
	it('is zero in the middle and ramps up toward each edge', () => {
		expect(edgeSpeed(300, 0, 600)).toBe(0);
		expect(edgeSpeed(EDGE, 0, 600)).toBe(0);
		expect(edgeSpeed(EDGE / 2, 0, 600)).toBeCloseTo(-MAX_SPEED / 2);
		expect(edgeSpeed(0, 0, 600)).toBe(-MAX_SPEED);
		expect(edgeSpeed(-50, 0, 600)).toBe(-MAX_SPEED);
		expect(edgeSpeed(600 - EDGE / 2, 0, 600)).toBeCloseTo(MAX_SPEED / 2);
		expect(edgeSpeed(700, 0, 600)).toBe(MAX_SPEED);
	});
	it('works for a scroller that is not at the top of the page', () => {
		expect(edgeSpeed(100, 100, 500)).toBe(-MAX_SPEED);
		expect(edgeSpeed(300, 100, 500)).toBe(0);
	});
});

describe('keptIn (the dragged row stays where the list shows)', () => {
	// The list shows from 100 to 700; the player bar covers what is below.
	const view = { top: 100, bottom: 700 };
	it('follows the pointer while the row shows whole', () => {
		expect(keptIn(300, 56, 0, view)).toBe(0);
		expect(keptIn(300, 56, 200, view)).toBe(200);
		expect(keptIn(300, 56, -150, view)).toBe(-150);
	});
	it('stops above the player bar, and at the top', () => {
		expect(300 + keptIn(300, 56, 480, view) + 56).toBe(700);
		expect(300 + keptIn(300, 56, -400, view)).toBe(100);
	});
	it('leaves a row that was picked up half hidden where it was, and lets it come out', () => {
		expect(keptIn(670, 56, 0, view)).toBe(0);
		expect(keptIn(670, 56, 40, view)).toBe(0);
		expect(keptIn(670, 56, -200, view)).toBe(-200);
		expect(keptIn(80, 56, -10, view)).toBe(0);
	});
});

describe('nearest', () => {
	it('looks outward from where the row should be', () => {
		const has = (list: string) => (at: number) => list[at] === 'x';
		expect(nearest(3, 6, has('x..x.x'))).toBe(3);
		expect(nearest(2, 6, has('x..x..'))).toBe(3);
		expect(nearest(5, 6, has('x.....'))).toBe(0);
		expect(nearest(0, 6, has('.....x'))).toBe(5);
		expect(nearest(2, 6, has('......'))).toBe(-1);
		expect(nearest(9, 6, has('.....x'))).toBe(5);
		expect(nearest(0, 0, () => true)).toBe(-1);
	});
});

describe('stepper (the arrow keys on a handle)', () => {
	beforeEach(() => void vi.useFakeTimers());
	afterEach(() => void vi.useRealTimers());

	/** A list that shows a move `answer` ms after it was asked for, and `late` ms after saying so; `no` refuses. */
	function list(songs: string, { answer = 0, late = 0, no = false } = {}) {
		const l = { songs, asked: [] as [number, number][], landed: 0 };
		const keys = stepper<string>({
			place: (song) => l.songs.indexOf(song),
			count: () => l.songs.length,
			move: async (from, to) => {
				l.asked.push([from, to]);
				await new Promise((r) => setTimeout(r, answer));
				if (no) throw new Error('no');
				const show = () => {
					const s = [...l.songs];
					s.splice(to, 0, ...s.splice(from, 1));
					l.songs = s.join('');
				};
				if (late) setTimeout(show, late);
				else show();
			},
			landed: () => void l.landed++
		});
		const press = (song: string, step: 1 | -1, repeat = false) => keys.press(song, l.songs.indexOf(song), step, repeat);
		return Object.assign(l, { keys, press });
	}

	it('moves the same song on with every press, also before the list shows the one before', async () => {
		for (const how of [{}, { answer: 100 }, { answer: 20, late: 90 }]) {
			const l = list('abcdef', how);
			l.press('b', 1);
			await vi.advanceTimersByTimeAsync(10);
			l.press('b', 1);
			await vi.advanceTimersByTimeAsync(10);
			l.press('b', 1);
			await vi.advanceTimersByTimeAsync(2000);
			expect(l.songs).toBe('acdebf');
			expect(l.keys.now).toBeNull();
		}
	});
	it('sends the presses that came meanwhile together, from where the song is by then', async () => {
		const l = list('abcdef', { answer: 100 });
		l.press('b', 1);
		l.press('b', 1);
		l.press('b', 1);
		await vi.advanceTimersByTimeAsync(1000);
		expect(l.asked).toEqual([[1, 2], [2, 4]]);
		expect(l.landed).toBe(2);
	});
	it('stops where the song is when a key held down comes up', async () => {
		const l = list('abcdefgh', { answer: 100 });
		l.press('a', 1);
		for (let ms = 0; ms < 250; ms += 30) {
			await vi.advanceTimersByTimeAsync(30);
			l.press('a', 1, true);
		}
		await vi.advanceTimersByTimeAsync(2000);
		expect(l.asked).toEqual([[0, 1], [1, 2], [2, 3]]);
		expect(l.songs).toBe('bcdaefgh');
	});
	it('stays in the list, and says nothing at its ends', async () => {
		const l = list('abc');
		l.press('a', -1);
		await vi.advanceTimersByTimeAsync(1000);
		expect(l.asked).toEqual([]);
		l.press('b', 1);
		l.press('b', 1);
		l.press('b', 1);
		await vi.advanceTimersByTimeAsync(1000);
		expect(l.songs).toBe('acb');
		expect(l.asked).toEqual([[1, 2]]);
	});
	it('drops the presses waiting behind a move that was refused, and takes the next one', async () => {
		const l = list('abcdef', { answer: 20, no: true });
		l.press('b', 1);
		l.press('b', 1);
		await vi.advanceTimersByTimeAsync(2000);
		expect(l.asked).toEqual([[1, 2]]);
		expect(l.songs).toBe('abcdef');
		expect(l.keys.now).toBeNull();
		l.press('b', -1);
		await vi.advanceTimersByTimeAsync(2000);
		expect(l.asked).toEqual([[1, 2], [1, 0]]);
	});
	it('ends when it is told to: the presses waiting are dropped', async () => {
		const l = list('abcdef', { answer: 50 });
		l.press('b', 1);
		l.press('b', 1);
		l.keys.stop();
		await vi.advanceTimersByTimeAsync(2000);
		expect(l.asked).toEqual([[1, 2]]);
		expect(l.landed).toBe(0);
	});
});

describe('the dragged song’s row', () => {
	/** How strong a plain selector is: classes, attributes and pseudo-classes (none of these has an id or needs its elements counted). */
	const strength = (sel: string) => (sel.match(/\.[\w-]+|\[[^\]]+\]|(?<!:):(?!not\()[\w-]+/g) ?? []).length;
	const css = shell.replace(/\/\*[\s\S]*?\*\//g, '');
	const rules = [...css.matchAll(/([^{};]+)\{([^{}]*)\}/g)].flatMap(([, sels, body], order) => sels!.split(',').map((sel) => ({ sel: sel.trim(), body: body!, order })));
	it.each(['trk-row', 'q-row'])('is solid, whatever else colours it (.%s)', (row) => {
		const solid = rules.find((r) => r.sel.startsWith(`.${row}.rd-drag`) && /background: var\(--wp-field\);/.test(r.body))!;
		const others = rules.filter((r) => r !== solid && new RegExp(`^\\.${row}[^ >]*$`).test(r.sel) && /background(-color)?:/.test(r.body));
		expect(others.length).toBeGreaterThan(0);
		for (const o of others) expect(strength(o.sel) < strength(solid.sel) || (strength(o.sel) === strength(solid.sel) && o.order < solid.order), o.sel).toBe(true);
	});
});
