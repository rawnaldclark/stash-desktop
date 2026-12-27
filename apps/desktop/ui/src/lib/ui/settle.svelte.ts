/**
 * A question that was just asked can't be answered yet. It often opens under the pointer, where the button or the menu entry was
 * that asked it, and the second click of a double click would answer it unread. For that long its answers are drawn dimmed and
 * take no press; Escape works at once.
 */

/** Windows takes two clicks for a double click up to 500 ms apart, unless the listener chose longer (`answers` sees to that). */
export const SETTLE_MS = 600;

export class Settle {
	/** The question can be answered. */
	ready = $state(true);
	private timer: ReturnType<typeof setTimeout> | undefined;

	/** The question is asked now. */
	begin(): void {
		this.end();
		this.ready = false;
		this.timer = setTimeout(() => (this.ready = true), SETTLE_MS);
	}
	/** It was answered, or let go. */
	end(): void {
		clearTimeout(this.timer);
		this.ready = true;
	}
	/** Whether this click answers it: not while it is new, and never the later click of a double click (`detail` counts them). */
	answers(e: Pick<MouseEvent, 'detail'>): boolean {
		return this.ready && e.detail < 2;
	}
}
