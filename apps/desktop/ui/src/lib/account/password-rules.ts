/**
 * The password rules (the web player's `sync/password-rules.ts`, word for word): hinted here as the listener types, and checked
 * again in the core (stash-core `link/passwords.rs`), both copies pinned to the same SHA-256 of the list
 * (password-rules.test.ts). The rules (docs/sync-v1.md §11.1; design 2026-11-28 §4.2): at least 10 characters, not
 * the Stash name, not one of the commonest passwords. No composition rules (no "one digit, one symbol"): length is what makes
 * an offline guess expensive, and the list below takes out the long passwords people reach for first.
 *
 * The list holds only passwords of 10 characters or more (shorter ones are refused by length already), lower-cased; a password
 * is compared lower-cased, so `Password123` is `password123`. It is short on purpose (a few hundred: 310 written out and
 * 104 word-and-year forms): it ships to every browser that opens the sign-in.
 */

export const MIN_PASSWORD = 10;

/** The commonest passwords of 10 characters or more: keyboard walks, counting, and the usual words with the usual numbers. */
const LITERAL = [
	// counting and repeats
	'1234567890', '12345678910', '1234567891', '0123456789', '0987654321', '9876543210', '1234512345', '1231231234', '1212121212', '1122334455',
	'1234554321', '123123123123', '123456123456', '123456654321', '112233445566', '1234567890123', '12345678901234567890', '123456789012', '1029384756', '1357924680',
	'1234567890a', '1234567890q', '1234567890z', '123456789a', '123456789q', '123456789z', 'a123456789', 'q123456789', 'z123456789', '123456789abc',
	'a1234567890', 'abc1234567', 'abc123456789', 'abcd123456', 'abcdefghij', 'abcdefghijk', 'abcdefghijkl', 'abcdefghijklmnopqrstuvwxyz', 'abcdef123456', 'abcde12345',
	'a1b2c3d4e5', 'a1b2c3d4e5f6', '1a2b3c4d5e', '1a2b3c4d5e6f', 'aa12345678', 'aaaa1111aaaa', 'aabbccddee', 'abcabcabcabc', 'abc123abc123', '123abc123abc',
	// keyboard walks
	'qwertyuiop', 'qwertyuiop1', 'qwertyuiop12', 'qwertyuiop123', 'qwertyuiop[]', 'qwertyuiopasdfghjkl', 'qwertyuiopasdfghjklzxcvbnm', 'qwerty1234', 'qwerty12345', 'qwerty123456',
	'qwerty1234567', 'qwerty123456789', 'qwertyqwerty', 'qwerty123qwerty', '1q2w3e4r5t', '1q2w3e4r5t6y', '1q2w3e4r5t6y7u', '1q2w3e4r5t6y7u8i9o0p', 'q1w2e3r4t5', 'q1w2e3r4t5y6',
	'1qaz2wsx3edc', '1qaz2wsx3edc4rfv', '1qazxsw23edc', 'zaq12wsxcde3', 'zaq1xsw2cde3', 'qazwsxedcr', 'qazwsxedcrfv', 'qazwsxedc123', 'qazwsx123456', '1qazzaq1qaz',
	'qweasdzxc1', 'qweasdzxc123', 'qwe123qwe123', '123qwe123qwe', '123qweasdzxc', 'asd123asd123', 'asdfghjkl1', 'asdfghjkl123', 'asdfghjkl;', "asdfghjkl;'",
	'asdfasdfasdf', 'asdfghjklzxcvbnm', 'zxcvbnm123', 'zxcvbnm1234', 'zxcvbnmasdfghjkl', 'zxcvbnmasdfghjklqwertyuiop', 'poiuytrewq', 'lkjhgfdsa1', 'mnbvcxz123', '0okm9ijn8uhb',
	// the word itself, and its usual disguises
	'password12', 'password123', 'password1234', 'password12345', 'password123456', 'password01', 'password11', 'password99', 'password00', 'password!1',
	'password1!', 'password123!', 'passwordpassword', 'password1password1', 'thisismypassword', 'mypassword', 'mypassword1', 'mypassword123', 'newpassword', 'newpassword1',
	'newpassword123', 'oldpassword', 'yourpassword', 'testpassword', 'defaultpassword', 'passw0rd12', 'passw0rd123', 'p@ssw0rd12', 'p@ssw0rd123', 'p@ssword123',
	'pa55word123', 'pa$$w0rd123', 'passphrase', 'passphrase1', 'correcthorsebatterystaple', 'correct horse battery staple', 'letmein123', 'letmein1234', 'letmeinplease', 'changeme123',
	'changeme1234', 'changeit123', 'welcome123', 'welcome1234', 'welcome12345', 'welcome123!', 'welcomehome', 'administrator', 'administrator1', 'admin12345',
	'admin123456', 'adminadmin', 'adminadmin1', 'rootrootroot', 'superuser1', 'trustno1trustno1', 'iamthebest', 'iamnumber1', 'nopassword', 'idontknow1',
	// names, teams, things
	'iloveyou12', 'iloveyou123', 'iloveyou1234', 'iloveyou12345', 'iloveyoubaby', 'iloveyouso', 'iloveyouforever', 'iloveyoumom', 'iloveyou143', 'iloveyou2much',
	'loveyouforever', 'mylove12345', 'sweetheart', 'sweetheart1', 'sunshine123', 'sunshine12', 'princess123', 'princess12', 'butterfly1', 'butterfly123',
	'chocolate1', 'chocolate123', 'strawberry', 'strawberry1', 'blackberry', 'blueberry1', 'basketball', 'basketball1', 'basketball23', 'volleyball',
	'volleyball1', 'football123', 'football12', 'baseball123', 'baseball12', 'cheerleader', 'skateboard', 'skateboard1', 'snowboard1', 'motorcycle',
	'liverpool1', 'liverpool123', 'manchester', 'manchester1', 'manchesterunited', 'chelsea123', 'arsenal123', 'barcelona1', 'barcelona123', 'realmadrid',
	'realmadrid1', 'juventus123', 'superman123', 'superman12', 'batman12345', 'spiderman1', 'spiderman123', 'starwars123', 'starwars12', 'pokemon123',
	'pokemon1234', 'pikachu123', 'minecraft1', 'minecraft123', 'playstation', 'playstation3', 'playstation4', 'playstation5', 'nintendo64', 'counterstrike',
	'spongebob1', 'spongebob123', 'linkinpark', 'linkinpark1', 'metallica1', 'metallica123', 'greenday123', 'slipknot666', 'christopher', 'christopher1',
	'christian1', 'elizabeth1', 'alexander1', 'alexander123', 'michael123', 'michael1234', 'jennifer123', 'jessica123', 'charlotte1', 'stephanie1',
	'california', 'california1', 'washington', 'washington1', 'losangeles', 'newyorkcity', 'beautiful1', 'beautiful123', 'wonderful1', 'incredible',
	'facebook12', 'facebook123', 'google1234', 'googlegoogle', 'internet12', 'internet123', 'computer12', 'computer123', 'samsung123', 'samsung1234',
	'iphone12345', 'android123', 'windows123', 'microsoft1', 'microsoft123', 'monkey12345', 'dragon12345', 'master12345', 'shadow12345', 'killer12345',
	'hello12345', 'helloworld', 'helloworld1', 'hello123456', 'test123456', 'test1234567', 'testtest12', 'testing123', 'testing1234', 'temp123456',
	'secret12345', 'secretpassword', 'topsecret1', 'private123', 'security123', 'freedom123', 'whatever123', 'whatever12', 'nothing123', 'something1',
	'stashstash', 'stashfm123', 'stash12345', 'musicmusic', 'ilovemusic', 'ilovemusic1', 'mymusic123', 'spotify123', 'spotify1234', 'youtube123'
] as const;

/** The usual word with a year after it (`summer2025`, `password2026`): kept as a rule, not as a hundred more lines. */
const YEAR_WORDS = ['password', 'welcome', 'summer', 'winter', 'spring', 'autumn', 'qwerty', 'iloveyou'] as const;
const FIRST_YEAR = 2018;
const YEAR_COUNT = 13;

/**
 * The whole list, built the first time a password is checked. Nothing is computed when this module loads, so a build that
 * never checks a password (one without Stash accounts) drops the list altogether.
 */
let built: ReadonlySet<string> | null = null;
function common(): ReadonlySet<string> {
	if (built) return built;
	const years = Array.from({ length: YEAR_COUNT }, (_, i) => String(FIRST_YEAR + i));
	const dated = YEAR_WORDS.flatMap((w) => years.map((y) => w + y)).filter((p) => [...p].length >= MIN_PASSWORD);
	return (built = new Set([...LITERAL, ...dated]));
}

/** How many passwords the list refuses (for the tests and the notes: it must stay "a few hundred"). */
export const commonCount = (): number => common().size;

/** The whole list, sorted: what its pin is made of (the core's `common_list`, one per line). */
export const commonList = (): string[] => [...common()].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));

/** One character repeated (`aaaaaaaaaa`, `0000000000`): as common as anything on the list, at any length. */
const oneCharacter = (p: string) => new Set(p).size === 1;

export type PasswordProblem = 'short' | 'name' | 'common';

/** The characters a password counts: code points of its NFC form (what is hashed), so an emoji or an accented letter is one. */
export const passwordLength = (password: string) => [...password.normalize('NFC')].length;

/**
 * Why `password` can't be used with the Stash name `name`, or null when it can. Checked in this order: too short, the name
 * itself (compared without case), one of the commonest passwords (compared lower-cased).
 */
export function passwordProblem(password: string, name: string): PasswordProblem | null {
	const p = password.normalize('NFC');
	if (passwordLength(p) < MIN_PASSWORD) return 'short';
	const low = p.toLowerCase();
	if (name && low === name.toLowerCase()) return 'name';
	if (common().has(low) || oneCharacter(low)) return 'common';
	return null;
}

/** The line under the password field, in the mockup's words where it has them. `good` colours it green. */
export function passwordHint(password: string, name: string): { text: string; good: boolean; bad: boolean } {
	const n = passwordLength(password);
	if (n === 0) return { text: '10 characters or more', good: false, bad: false };
	const why = passwordProblem(password, name);
	if (why === 'short') return { text: `${MIN_PASSWORD - n} more to go`, good: false, bad: false };
	if (why === 'name') return { text: "Your password can't be your Stash name.", good: false, bad: true };
	if (why === 'common') return { text: 'That one is too common. Try another.', good: false, bad: true };
	return { text: 'Good to go', good: true, bad: false };
}
