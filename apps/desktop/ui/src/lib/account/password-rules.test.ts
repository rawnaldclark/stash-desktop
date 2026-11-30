import { describe, expect, it } from 'vitest';
// The core's copy of the list and its pin, read as text (stash-core `link/passwords.rs`).
import rust from '../../../../../../crates/stash-core/src/link/passwords.rs?raw';
import { commonCount, commonList, MIN_PASSWORD, passwordHint, passwordProblem } from './password-rules';

/** The core's pin of its copy of the list (`COMMON_SHA256`): both copies are the web's. */
function corePin(): string {
	const m = rust.match(/pub const COMMON_SHA256: &str = "([0-9a-f]{64})";/);
	if (!m) throw new Error('COMMON_SHA256 not found in passwords.rs');
	return m[1]!;
}

async function sha256(text: string): Promise<string> {
	const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text));
	return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, '0')).join('');
}

describe('the password rules', () => {
	it('hold the same list as the core: the same SHA-256, one per line, sorted', async () => {
		const sha = await sha256(commonList().join('\n'));
		expect(sha).toBe('bdd5367a81d9b09db075a35e8a1b95c8e60016dda7ae721d570c91b93c928330');
		expect(sha).toBe(corePin());
		expect(commonCount()).toBe(414);
	});

	it('refuse a short password, the name, and a common one, in that order', () => {
		expect(MIN_PASSWORD).toBe(10);
		expect(passwordProblem('violet', 'listener_one')).toBe('short');
		expect(passwordProblem('Listener_One', 'listener_one')).toBe('name');
		expect(passwordProblem('QwertyUIOP', 'listener_one')).toBe('common');
		expect(passwordProblem('summer2025', 'x')).toBe('common');
		expect(passwordProblem('aaaaaaaaaaaa', 'x')).toBe('common');
		expect(passwordProblem('violet tram seven kettle', 'listener_one')).toBeNull();
	});

	it('say so under the field in the mockup’s words', () => {
		expect(passwordHint('', 'x').text).toBe('10 characters or more');
		expect(passwordHint('violet', 'x').text).toBe('4 more to go');
		expect(passwordHint('qwertyuiop', 'x')).toEqual({ text: 'That one is too common. Try another.', good: false, bad: true });
		expect(passwordHint('violet tram seven kettle', 'x')).toEqual({ text: 'Good to go', good: true, bad: false });
		// A character is a code point of the NFC form: an emoji or an accented letter counts once.
		expect(passwordHint('café ♫♫♫♫', 'x').text).toBe('1 more to go');
	});
});
