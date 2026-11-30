/**
 * The text of a Stash name and a recovery code, for the fields' hints (the web player's `sync/account-crypto.ts`, its names and
 * the code's groups and reading; nothing else of it). No crypto is in the window: the core checks every name and code again.
 */

/** A Stash name: 3 to 24 of `a-z 0-9 _`. The server folds nothing, so the window lower-cases as it is typed. */
export const NAME = /^[a-z0-9_]{3,24}$/;
export const isAccountName = (s: unknown): s is string => typeof s === 'string' && NAME.test(s);
/** What a name field holds as it is typed: lower-cased, anything outside `a-z 0-9 _` dropped, at most 24 characters. */
export const typedName = (s: string) => s.toLowerCase().replace(/[^a-z0-9_]/g, '').slice(0, 24);
/**
 * Names nobody can take (the server's list, which is public). Known here only so the name step can say "taken" before the
 * account is made; the server is what decides.
 */
export const RESERVED_NAMES: ReadonlySet<string> = new Set(['stash', 'admin', 'support', 'official', 'staff', 'help', 'moderator', 'mod', 'root', 'system', 'security', 'null', 'undefined', 'me', 'you']);

/** What was typed, reduced to the code's own characters (any case, spaces and dashes dropped). */
export const typedRecovery = (typed: string) => typed.toUpperCase().replace(/[\s-]/g, '');
/** The code as it is shown and saved: 6 groups of 4 (dashes, if the code has them, are left out). */
export const recoveryGroups = (code: string): string[] => typedRecovery(code).match(/.{4}/g) ?? [];
/** The code as it is written down: six groups of four, with dashes. */
export const writtenCode = (code: string) => recoveryGroups(code).join('-');
/** Whether what was typed is a whole recovery code (24 of `A–Z 2–7` once case, spaces and dashes are set aside). */
export const isRecoveryCode = (typed: string) => /^[A-Z2-7]{24}$/.test(typedRecovery(typed));
