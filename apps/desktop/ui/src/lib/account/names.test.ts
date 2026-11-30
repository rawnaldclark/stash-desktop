import { describe, expect, it } from 'vitest';
import { isAccountName, isRecoveryCode, recoveryGroups, RESERVED_NAMES, typedName, typedRecovery, writtenCode } from './names';

describe('Stash names', () => {
	it('are lower-cased as typed, keep only a-z 0-9 _, and stop at 24', () => {
		expect(typedName('Listener One!')).toBe('listenerone');
		expect(typedName('Rawn_C-2026')).toBe('rawn_c2026');
		expect(typedName('a'.repeat(30))).toHaveLength(24);
	});
	it('are 3 to 24 of them', () => {
		expect(isAccountName('ab')).toBe(false);
		expect(isAccountName('abc')).toBe(true);
		expect(isAccountName('a'.repeat(24))).toBe(true);
		expect(isAccountName('a'.repeat(25))).toBe(false);
		expect(isAccountName('Abc')).toBe(false);
	});
	it('know the server’s reserved list', () => {
		expect([...RESERVED_NAMES]).toHaveLength(15);
		expect(RESERVED_NAMES.has('stash') && RESERVED_NAMES.has('admin')).toBe(true);
	});
});

describe('recovery codes', () => {
	const code = 'K7QF3M2XTZ2HAWJD4RNC6VPA';
	it('are shown in six groups of four, with or without the core’s dashes', () => {
		expect(recoveryGroups(code)).toEqual(['K7QF', '3M2X', 'TZ2H', 'AWJD', '4RNC', '6VPA']);
		expect(recoveryGroups('K7QF-3M2X-TZ2H-AWJD-4RNC-6VPA')).toEqual(recoveryGroups(code));
		expect(writtenCode(code)).toBe('K7QF-3M2X-TZ2H-AWJD-4RNC-6VPA');
	});
	it('are read in any case, with spaces or dashes, and only whole', () => {
		expect(typedRecovery('k7qf-3m2x tz2h')).toBe('K7QF3M2XTZ2H');
		expect(isRecoveryCode('k7qf-3m2x-tz2h-awjd-4rnc-6vpa')).toBe(true);
		expect(isRecoveryCode('K7QF-3M2X-TZ2H-AWJD-4RNC')).toBe(false);
		// 0, 1, 8 and 9 are not in the code's alphabet.
		expect(isRecoveryCode('K7QF3M2XTZ2HAWJD4RNC6VP1')).toBe(false);
		expect(isRecoveryCode('K7QF3M9XTZ2H8WJD4RNC6VPA')).toBe(false);
	});
});
