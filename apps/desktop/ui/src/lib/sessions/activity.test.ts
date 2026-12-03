import { describe, expect, it } from 'vitest';
import { ACTIVITY_MAX, agoText, arrivals, noted, recent, verbOf, type Activity } from './activity';

describe('the room’s activity, kept for the session', () => {
	it('keeps the newest first, and stops growing at its cap', () => {
		let log: Activity[] = [];
		log = noted(log, 'join', 'a', 'Maya', '', 1);
		log = noted(log, 'face', 'a', 'Maya', '(⌐■_■)', 2);
		expect(log.map((x) => x.kind)).toEqual(['face', 'join']);
		for (let i = 0; i < ACTIVITY_MAX + 20; i++) log = noted(log, 'phrase', 'b', 'Sam', 'Tune!', 10 + i);
		expect(log).toHaveLength(ACTIVITY_MAX);
		expect(log[0]!.at).toBe(10 + ACTIVITY_MAX + 19);
	});

	it('"just now" lists the newest four faces and phrases, never joins or requests', () => {
		let log: Activity[] = [];
		log = noted(log, 'face', 'a', 'Maya', 'ʕ•ᴥ•ʔ');
		log = noted(log, 'phrase', 'b', 'Sam', 'Chills');
		log = noted(log, 'join', 'c', 'Jo', '');
		log = noted(log, 'request', 'b', 'Sam', 'Dreams · The Cranberries');
		log = noted(log, 'face', 'b', 'Sam', '♪♫♪');
		log = noted(log, 'face', 'a', 'Maya', '<3');
		log = noted(log, 'phrase', 'a', 'Maya', 'Tune!');
		expect(recent(log).map((x) => x.text)).toEqual(['Tune!', '<3', '♪♫♪', 'Chills']);
	});

	it('who tuned in: new people only, never the host or this window', () => {
		const before = [{ id: 'h' }, { id: 'a' }];
		const now = [{ id: 'h' }, { id: 'a' }, { id: 'b' }, { id: 'me' }];
		expect(arrivals(before, now, ['h', 'me']).map((m) => m.id)).toEqual(['b']);
	});

	it('says when and what in words', () => {
		expect(agoText(0, 30_000)).toBe('now');
		expect(agoText(0, 3 * 60_000)).toBe('3 min');
		expect(agoText(0, 65 * 60_000)).toBe('1 h 05');
		expect([verbOf('face'), verbOf('phrase'), verbOf('join'), verbOf('request')]).toEqual(['reacted', 'said', 'tuned in', 'asked for']);
	});
});
