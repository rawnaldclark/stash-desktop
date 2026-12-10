<!-- The drag handle on the inner edge of the sidebar (`side`) or the queue panel (`queue`): drag, arrow keys, double-click for the default.
     Dragging the sidebar narrower than its least width folds it to the rail, dragging out of the rail unfolds it. -->
<script lang="ts">
	import { ui } from './state.svelte';
	import { dragSide, clampQueue, queueRoom, sideRoom, QUEUE, SIDE, STEP } from './widths';

	let { edge }: { edge: 'side' | 'queue' } = $props();
	const isSide = $derived(edge === 'side');
	let dragging = $state(false);

	const cols = $derived(ui.cols);
	const now = $derived(isSide ? cols.side : cols.queue);
	const min = $derived(isSide ? SIDE.rail : QUEUE.min);
	const max = $derived(isSide ? sideRoom(ui.w, cols.queue) : queueRoom(ui.w, cols.side));

	/** Put the edge where the pointer (or a key) says: `x` is the sidebar's width, or the queue's. */
	function put(x: number) {
		if (isSide) {
			const to = dragSide(x);
			if (to === 'rail') {
				if (!ui.sideFolded) ui.foldSide(true);
				return;
			}
			if (ui.sideFolded) ui.foldSide(false);
			ui.setSideW(Math.min(to, sideRoom(ui.w, cols.queue)));
		} else ui.setQueueW(Math.min(clampQueue(x), queueRoom(ui.w, cols.side)));
	}
	const reset = () => {
		if (isSide) {
			ui.setSideW(null);
			if (ui.sideFolded) ui.foldSide(false);
		} else ui.setQueueW(null);
	};
	const down = (e: PointerEvent) => {
		if (e.button !== 0) return;
		e.preventDefault();
		(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
		dragging = true;
		document.body.classList.add('resizing');
	};
	const move = (e: PointerEvent) => {
		if (!dragging) return;
		const r = (e.currentTarget as HTMLElement).parentElement!.getBoundingClientRect();
		put(isSide ? e.clientX - r.left : r.right - e.clientX);
	};
	const up = () => {
		dragging = false;
		document.body.classList.remove('resizing');
	};
	const key = (e: KeyboardEvent) => {
		const grow = e.key === (isSide ? 'ArrowRight' : 'ArrowLeft');
		const shrink = e.key === (isSide ? 'ArrowLeft' : 'ArrowRight');
		if (!grow && !shrink) return;
		e.preventDefault();
		e.stopPropagation();
		if (isSide && ui.sideFolded) {
			if (grow) put(SIDE.min);
		} else if (isSide && shrink && now - STEP < SIDE.min) ui.foldSide(true);
		else put(now + (grow ? STEP : -STEP));
	};
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions (a focusable separator is a widget: the window splitter pattern) -->
<div
	class="rz rz-{edge}"
	class:drag={dragging}
	role="separator"
	aria-orientation="vertical"
	aria-label={isSide ? 'Sidebar width' : 'Queue width'}
	aria-valuenow={now}
	aria-valuemin={min}
	aria-valuemax={max}
	tabindex="0"
	title="Drag to resize, double-click to reset"
	onpointerdown={down}
	onpointermove={move}
	onpointerup={up}
	onpointercancel={up}
	onlostpointercapture={up}
	ondblclick={reset}
	onkeydown={key}
></div>
