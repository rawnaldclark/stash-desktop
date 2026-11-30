/**
 * Getting a recovery code off the screen, the three ways the screens offer (design 2026-11-28 §4.3; the web player's
 * `account/recovery-out.ts`): a text file, the clipboard, a printed sheet. The code is shown once and never stored in the
 * window, so these run only while it is on screen. The file is the core's (it holds the code until "I've saved it" and asks
 * where with the system's own save dialog); Copy and Print are the window's.
 */
import { saveCodeFile as saveInCore } from './account-client';
import { writtenCode } from './names';

const ADVICE = 'Keep this somewhere safe. With your Stash name, it opens your Stash if you forget your password. Anyone who has it can open your Stash too.';

/** Saves the code on screen as `stash-recovery-code.txt`, where the listener chooses. What to say after: null when they cancelled. */
export async function saveCodeFile(): Promise<string | null> {
	try {
		return (await saveInCore()) ? 'Saved as a file' : null;
	} catch {
		return 'Couldn’t save it. Copy it or write it down instead.';
	}
}

/** Copies the code. False when the window refused (no permission): the listener writes it down instead. */
export async function copyCode(code: string): Promise<boolean> {
	try {
		await navigator.clipboard.writeText(writtenCode(code));
		return true;
	} catch {
		return false;
	}
}

/**
 * Prints the code alone, from a blank frame built with text nodes only (no markup from the name), so the window behind is not
 * printed and nothing typed can become HTML.
 */
export function printCode(name: string, code: string): void {
	const f = document.createElement('iframe');
	f.setAttribute('aria-hidden', 'true');
	f.style.cssText = 'position:fixed;width:0;height:0;border:0;visibility:hidden';
	document.body.append(f);
	const d = f.contentDocument;
	if (!d) return void f.remove();
	const line = (tag: string, text: string, style: string) => {
		const el = d.createElement(tag);
		el.textContent = text;
		el.setAttribute('style', style);
		d.body.append(el);
	};
	d.title = 'Stash recovery code';
	line('h1', 'Stash recovery code', 'font: 700 22px system-ui, sans-serif; margin: 0 0 20px');
	line('p', `Stash name: ${name}`, 'font: 16px system-ui, sans-serif; margin: 0 0 8px');
	line('p', writtenCode(code), 'font: 700 22px ui-monospace, Consolas, monospace; letter-spacing: 2px; margin: 0 0 20px');
	line('p', ADVICE, 'font: 14px system-ui, sans-serif; margin: 0');
	f.contentWindow?.focus();
	f.contentWindow?.print();
	setTimeout(() => f.remove(), 60_000);
}
