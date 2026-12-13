import { describe, expect, it } from 'vitest';
import { communityOff, communityShown, stripShown } from './visible';

const base = { local: false, offline: false, on: true as boolean | null };

describe('when Home shows Community', () => {
	it('shows it when streaming, online and switched on', () => {
		expect(communityOff(base)).toBeNull();
		expect(communityShown(base)).toBe(true);
	});
	it('hides it in local-files mode, even when switched on', () => {
		expect(communityOff({ ...base, local: true })).toBe('local');
		expect(communityShown({ ...base, local: true, offline: true })).toBe(false);
	});
	it('hides it offline, and when an answer said it is offline', () => {
		expect(communityOff({ ...base, offline: true })).toBe('offline');
		expect(communityOff({ ...base, unavailable: 'offline' })).toBe('offline');
	});
	it('hides it when switched off, or when an answer said it is off', () => {
		expect(communityOff({ ...base, on: false })).toBe('switched-off');
		expect(communityOff({ ...base, unavailable: 'off' })).toBe('switched-off');
	});
	it('shows nothing, and asks nothing, until the core has said how Stash runs', () => {
		expect(communityOff({ ...base, modeKnown: false })).toBe('unknown');
		expect(communityOff({ ...base, modeKnown: true })).toBeNull();
	});
	it('shows nothing until the core has said what the switch is', () => {
		expect(communityOff({ ...base, on: null })).toBe('unknown');
		expect(communityShown({ ...base, on: null })).toBe(false);
	});
});

describe('the live strip', () => {
	it('is drawn when built in and the service has Sessions on (or not asked yet)', () => {
		expect(stripShown({ enabled: true, on: true, offline: false })).toBe(true);
		expect(stripShown({ enabled: true, on: null, offline: false })).toBe(true);
	});
	it('is hidden when Sessions are not built in, off at the service (sessions_off), or offline', () => {
		expect(stripShown({ enabled: false, on: true, offline: false })).toBe(false);
		expect(stripShown({ enabled: true, on: false, offline: false })).toBe(false);
		expect(stripShown({ enabled: true, on: true, offline: true })).toBe(false);
	});
});
