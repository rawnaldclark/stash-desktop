/**
 * Back (a mouse's own button, Alt+Left) while something is open over the page closes that and leaves the page where it is: a native
 * dialog (Home layout, the sign-in), else a menu (what opened it has the focus again, as after Escape), the command palette or the list
 * of keys, else the Up next sheet. One at a time, the topmost first. Over a dialog with something typed or asked in it (Edit tags, a smart playlist, a delete, a post) Back does nothing.
 */
import type { ui as State } from './state.svelte';
type Open = Pick<typeof State, 'menu' | 'choices' | 'palette' | 'keys' | 'smart' | 'editing' | 'deleting' | 'filling' | 'posting' | 'sheet'> & { readonly sheetMode: boolean };
type Dialog = Pick<HTMLDialogElement, 'dispatchEvent' | 'close'>;

/** Closes the topmost thing open over the page; false when there is none, and Back goes back. */
export function closeTop(ui: Open, dialogs: ArrayLike<Dialog> = document.querySelectorAll<HTMLDialogElement>('dialog[open]')): boolean {
	const dialog = dialogs[dialogs.length - 1];
	// Escape's own way: the dialog may take it from there, or refuse (a step of the sign-in that can't be left half way)
	if (dialog) {
		if (dialog.dispatchEvent(new Event('cancel', { cancelable: true }))) dialog.close();
	} else if (ui.menu || ui.choices) {
		const from = (ui.menu ?? ui.choices)?.anchor;
		ui.menu = ui.choices = null;
		if (from?.isConnected) from.focus();
	} else if (ui.palette || ui.keys) ui.palette = ui.keys = false;
	else if (ui.smart || ui.editing || ui.deleting || ui.filling || ui.posting) return true;
	else if (ui.sheet && ui.sheetMode) ui.sheet = false;
	else return false;
	return true;
}
