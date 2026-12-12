import { beforeEach, describe, expect, it, vi } from 'vitest';

const goto = vi.fn(async (_to: string) => {});
vi.mock('$app/navigation', () => ({ goto: (to: string) => goto(to) }));
vi.mock('../core', () => ({ unfound: vi.fn(), setAside: vi.fn(async () => ({ open: 1, marked: [7] })) }));

import { NF } from './unfound.svelte';

describe('showing a song that was not found', () => {
	beforeEach(() => goto.mockClear());

	it('opens Downloads on its Not found section, on that song, and each ask is its own address', async () => {
		await NF.show(7);
		await NF.show(7);
		const [a, b] = goto.mock.calls.map((c) => c[0]);
		expect(a).toMatch(/^\/library\?tab=downloads&section=notfound&song=7&n=\d+$/);
		expect(b).not.toBe(a);
		expect(NF.open).toBe(1);
	});
});
