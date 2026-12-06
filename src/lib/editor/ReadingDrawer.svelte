<script lang="ts">
	import { tick, onDestroy } from 'svelte';
	import IconChevronLeft from '~icons/lucide/chevron-left';
	import IconChevronUp from '~icons/lucide/chevron-up';
	import IconChevronDown from '~icons/lucide/chevron-down';
	import IconSearch from '~icons/lucide/search';
	import IconMenu from '~icons/lucide/menu';
	import IconX from '~icons/lucide/x';

	interface Props {
		root: HTMLElement | null;
		html: string;
		visible: boolean;
		open?: boolean;
	}
	let { root, html, visible, open = $bindable(false) }: Props = $props();
	let tab = $state<'search' | 'headings'>('headings');
	let query = $state('');
	type TextTarget = { start: number; end: number };
	type Heading = { element?: HTMLElement; offset?: number; level: number; text: string };
	let matches = $state<(Range | TextTarget)[]>([]);
	let activeMatch = $state(0);
	let headings = $state<Heading[]>([]);
	let gesture: { x: number; y: number } | null = null;
	let handle: HTMLButtonElement | undefined = $state();
	let panel: HTMLDivElement | undefined = $state();
	let viewportHeight = $state(0);
	let viewportTop = $state(0);
	const viewportStyle = $derived(viewportHeight ? `--reading-top: ${viewportTop + viewportHeight * 0.6}px; --reading-height: ${viewportHeight * 0.4}px` : '');
	$effect(() => {
		const viewport = window.visualViewport;
		const update = () => { viewportHeight = viewport?.height ?? window.innerHeight; viewportTop = viewport?.offsetTop ?? 0; };
		update();
		viewport?.addEventListener('resize', update);
		viewport?.addEventListener('scroll', update);
		window.addEventListener('resize', update);
		return () => { viewport?.removeEventListener('resize', update); viewport?.removeEventListener('scroll', update); window.removeEventListener('resize', update); };
	});

	function findTextTargets(text: string, needle: string): TextTarget[] {
		if (!needle.trim()) return [];
		const escaped = needle.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
		return [...text.matchAll(new RegExp(escaped, 'giu'))].map(match => ({ start: match.index!, end: match.index! + match[0].length }));
	}

	function sourceHeadings(text: string): Heading[] {
		const result: Heading[] = [];
		let offset = 0;
		let fence: string | null = null;
		let previous: { text: string; offset: number } | null = null;
		for (const line of text.split('\n')) {
			const marker = line.match(/^ {0,3}(`{3,}|~{3,})/);
			if (marker) {
				if (!fence) fence = marker[1];
				else if (marker[1][0] === fence[0] && marker[1].length >= fence.length) fence = null;
				previous = null;
			} else if (!fence) {
				const atx = line.match(/^ {0,3}(#{1,6})(?:[ \t]+(.*)|$)/);
				if (atx) result.push({ offset, level: atx[1].length, text: atx[2]?.replace(/[ \t]+#+[ \t]*$/, '').trim() || 'Untitled heading' });
				else if (previous && /^ {0,3}(?:=+|-+)[ \t]*$/.test(line)) result.push({ offset: previous.offset, level: line.trim()[0] === '=' ? 1 : 2, text: previous.text.trim() });
				previous = line.trim() && !atx ? { text: line, offset } : null;
			}
			offset += line.length + 1;
		}
		return result;
	}

	// Ranges point into rendered text only. Searching never changes the Markdown,
	// its markup, file metadata, or the editor's undo/dirty state.
	function findRanges(content: HTMLElement, needle: string): Range[] {
		if (!needle.trim()) return [];
		const walker = document.createTreeWalker(content, NodeFilter.SHOW_TEXT);
		const parts: { node: Text; start: number; end: number }[] = [];
		let text = '';
		let previousBlock: Element | null = null;
		let node: Node | null;
		while ((node = walker.nextNode())) {
			const parent = node.parentElement;
			if (!parent || parent.closest('script,style,[hidden]')) continue;
			const block = parent.closest('p,li,pre,td,th,h1,h2,h3,h4,h5,h6');
			if (parts.length && (block !== previousBlock || node.previousSibling?.nodeName === 'BR')) text += '\n';
			const start = text.length;
			text += node.textContent ?? '';
			parts.push({ node: node as Text, start, end: text.length });
			previousBlock = block;
		}
		const escaped = needle.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
		const result: Range[] = [];
		for (const match of text.matchAll(new RegExp(escaped, 'giu'))) {
			const start = match.index!;
			const end = start + match[0].length;
			const first = parts.find((part) => part.start <= start && part.end > start);
			const last = parts.find((part) => part.start < end && part.end >= end);
			if (!first || !last) continue;
			const range = document.createRange();
			range.setStart(first.node, start - first.start);
			range.setEnd(last.node, end - last.start);
			result.push(range);
		}
		return result;
	}

	type HighlightRegistry = { set(name: string, value: unknown): void; delete(name: string): void };
	function highlightApi() {
		return {
			registry: (globalThis.CSS as typeof CSS & { highlights?: HighlightRegistry })?.highlights,
			Highlight: (globalThis as typeof globalThis & { Highlight?: new (...ranges: Range[]) => unknown }).Highlight
		};
	}
	function clearHighlights() {
		const { registry } = highlightApi();
		registry?.delete('daylight-reading-find');
		registry?.delete('daylight-reading-current');
	}

	let previousSearch = '';
	let previousRoot: HTMLElement | null = null;
	$effect(() => {
		const content = root;
		const search = query;
		const shown = visible;
		html; // Rebuild targets after the working Markdown or active surface changes.
		let cancelled = false;
		const rebuild = () => void tick().then(() => {
			if (cancelled) return;
			if (!shown || !content) {
				open = false;
				matches = [];
				headings = [];
				return;
			}
			if (content instanceof HTMLTextAreaElement) {
				headings = sourceHeadings(content.value);
				matches = findTextTargets(content.value, search);
			} else {
				headings = [...content.querySelectorAll<HTMLElement>('h1,h2,h3,h4,h5,h6')]
					.map((element) => ({ element, level: Number(element.tagName[1]), text: element.textContent?.trim() || 'Untitled heading' }));
				matches = findRanges(content, search);
			}
			const changedSearch = search !== previousSearch || content !== previousRoot;
			activeMatch = changedSearch ? 0 : Math.min(activeMatch, Math.max(0, matches.length - 1));
			if (open && changedSearch && matches[activeMatch]) scrollToMatch(matches[activeMatch]);
			previousSearch = search;
			previousRoot = content;
		});
		// Milkdown mounts asynchronously and also changes its DOM before its
		// Markdown listener runs. Keep targets current through both transitions.
		const observer = new MutationObserver(rebuild);
		if (content && !(content instanceof HTMLTextAreaElement)) observer.observe(content, { childList: true, characterData: true, subtree: true });
		rebuild();
		return () => { cancelled = true; observer.disconnect(); };
	});

	$effect(() => {
		clearHighlights();
		if (!visible || !query.trim()) return;
		const { registry, Highlight } = highlightApi();
		if (registry && Highlight) {
			registry.set('daylight-reading-find', new Highlight(...matches.filter((match): match is Range => match instanceof Range)));
			const current = matches[activeMatch];
			if (current instanceof Range) registry.set('daylight-reading-current', new Highlight(current));
		}
	});
	onDestroy(clearHighlights);

	function reveal(element: HTMLElement | null) {
		for (let parent = element; parent; parent = parent.parentElement) {
			if (parent instanceof HTMLDetailsElement) parent.open = true;
		}
	}
	function scrollToBounds(element: HTMLElement | null, bounds: DOMRect) {
		const visibleHeight = window.visualViewport?.height ?? window.innerHeight;
		const visibleTop = window.visualViewport?.offsetTop ?? 0;
		for (let parent = element; parent; parent = parent.parentElement) {
			if (parent.scrollHeight > parent.clientHeight && /auto|scroll/.test(getComputedStyle(parent).overflowY)) {
				const frame = parent.getBoundingClientRect();
				parent.scrollBy({ top: bounds.top - Math.max(frame.top, visibleTop) - Math.min(parent.clientHeight, visibleHeight) * 0.3, behavior: 'instant' });
				return;
			}
		}
		window.scrollBy({ top: bounds.top - visibleTop - visibleHeight * 0.3, behavior: 'instant' });
	}
	function scrollToMatch(target: Range | TextTarget) {
		if (target instanceof Range) {
			reveal(target.startContainer.parentElement);
			scrollToBounds(target.startContainer.parentElement, target.getBoundingClientRect());
			return;
		}
		if (!(root instanceof HTMLTextAreaElement)) return;
		// A disposable mirror measures wrapped source lines without changing text,
		// dispatching input, or focusing the textarea (which would summon the IME).
		const mirror = document.createElement('div');
		const style = getComputedStyle(root);
		for (const property of ['font', 'line-height', 'letter-spacing', 'tab-size', 'padding', 'border', 'box-sizing', 'word-break', 'overflow-wrap']) mirror.style.setProperty(property, style.getPropertyValue(property));
		Object.assign(mirror.style, { position: 'fixed', left: '-10000px', top: '0', visibility: 'hidden', whiteSpace: 'pre-wrap', width: `${root.getBoundingClientRect().width}px` });
		mirror.append(document.createTextNode(root.value.slice(0, target.start)));
		const marker = document.createElement('span');
		marker.textContent = root.value.slice(target.start, target.end) || '\u200b';
		mirror.append(marker, document.createTextNode(root.value.slice(target.end)));
		document.body.append(mirror);
		const measured = marker.getBoundingClientRect();
		const frame = root.getBoundingClientRect();
		const bounds = new DOMRect(frame.left + measured.left - mirror.getBoundingClientRect().left, frame.top + measured.top - root.scrollTop, measured.width, measured.height);
		mirror.remove();
		root.setSelectionRange(target.start, target.end);
		scrollToBounds(root.parentElement, bounds);
	}
	function jumpToHeading(heading: Heading) {
		if (heading.element) {
			reveal(heading.element);
			heading.element.scrollIntoView({ block: 'start', behavior: 'instant' });
		} else if (heading.offset !== undefined) scrollToMatch({ start: heading.offset, end: heading.offset });
		close();
	}

	function navigateMatch(direction: number) {
		if (!matches.length) return;
		activeMatch = (activeMatch + direction + matches.length) % matches.length;
		const range = matches[activeMatch];
		const { registry, Highlight } = highlightApi();
		if (range instanceof Range && (!registry || !Highlight)) {
			const selection = window.getSelection();
			selection?.removeAllRanges();
			selection?.addRange(range.cloneRange());
		}
		// Leave the selected text above the panel, rather than hiding it behind it.
		scrollToMatch(range);
	}
	function close() {
		open = false;
		void tick().then(() => handle?.focus({ preventScroll: true }));
	}
	function show() {
		open = true;
		void tick().then(() => panel?.focus({ preventScroll: true }));
	}
	function onKeydown(event: KeyboardEvent) {
		if (!visible) return;
		if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'f') {
			event.preventDefault();
			tab = 'search';
			show();
			void tick().then(() => panel?.querySelector<HTMLInputElement>('input')?.focus());
		} else if (event.key === 'Escape' && open) {
			event.preventDefault();
			event.stopPropagation();
			close();
		}
	}
	function onPointerDown(event: PointerEvent) {
		gesture = { x: event.clientX, y: event.clientY };
		(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
	}
	function onPointerUp(event: PointerEvent) {
		if (!gesture) return;
		const dx = event.clientX - gesture.x;
		const dy = Math.abs(event.clientY - gesture.y);
		gesture = null;
		if (dx < -30 && Math.abs(dx) > dy) show();
	}
</script>

<svelte:window onkeydown={onKeydown} />

{#if visible}
	{#if !open}
		<button
			bind:this={handle}
			type="button"
			class="reading-handle"
			style={viewportStyle}
			aria-label="Open reading tools"
			aria-expanded="false"
			aria-controls="reading-drawer"
			title="Reading tools (Ctrl/Cmd+M)"
			onclick={show}
			onpointerdown={onPointerDown}
			onpointerup={onPointerUp}
			onpointercancel={() => (gesture = null)}
		><IconChevronLeft width="22" height="22" /></button>
	{:else}
		<div bind:this={panel} id="reading-drawer" class="reading-drawer" style={viewportStyle} role="region" aria-label="Reading tools" tabindex="-1">
			<div class="reading-tabs">
				<button type="button" class:active={tab === 'search'} aria-label="Search within document" aria-pressed={tab === 'search'} title="Search within document" onclick={() => (tab = 'search')}><IconSearch width="22" height="22" /></button>
				<button type="button" class:active={tab === 'headings'} aria-label="Document headings" aria-pressed={tab === 'headings'} title="Document headings" onclick={() => (tab = 'headings')}><IconMenu width="22" height="22" /></button>
				<button type="button" class="reading-close" aria-label="Close reading tools" title="Close" onclick={close}><IconX width="19" height="19" /></button>
			</div>
			{#if tab === 'search'}
				<div class="reading-search">
					<label for="reading-query">Find in this file</label>
					<input id="reading-query" type="search" bind:value={query} placeholder="Search text" autocomplete="off" spellcheck="false" onkeydown={(event) => { if (event.key === 'Enter') { event.preventDefault(); navigateMatch(event.shiftKey ? -1 : 1); } }} />
					<div class="reading-results">
						<span role="status" aria-live="polite">{query.trim() ? (matches.length ? `${activeMatch + 1} of ${matches.length}` : 'No matches') : 'Search the open document'}</span>
						<button type="button" aria-label="Previous match" disabled={!matches.length} onclick={() => navigateMatch(-1)}><IconChevronUp width="20" height="20" /></button>
						<button type="button" aria-label="Next match" disabled={!matches.length} onclick={() => navigateMatch(1)}><IconChevronDown width="20" height="20" /></button>
					</div>
				</div>
			{:else}
				<nav class="reading-headings" aria-label="Document headings">
					{#each headings as heading}
						<button type="button" style:padding-left={`${16 + (heading.level - 1) * 12}px`} onclick={() => jumpToHeading(heading)}>{heading.text}</button>
					{:else}
						<p>No headings in this file.</p>
					{/each}
				</nav>
			{/if}
		</div>
	{/if}
{/if}

<style>
	.reading-handle, .reading-drawer {
		position: fixed;
		right: max(0px, env(safe-area-inset-right, 0px));
		top: var(--reading-top, 60%);
		z-index: 70;
		font-family: var(--base-font-family, 'IBM Plex Sans', sans-serif);
		color: rgb(var(--color-surface-900));
		background: rgb(var(--color-surface-50));
	}
	.reading-handle {
		width: 26px;
		height: 30px;
		padding: 0;
		border: 1px solid rgb(var(--color-surface-400));
		border-right: 0;
		border-radius: 5px 0 0 5px;
		display: grid;
		place-items: center;
		touch-action: pan-y;
		cursor: pointer;
	}
	.reading-drawer {
		width: min(320px, calc(100vw - 32px));
		max-height: calc(var(--reading-height, 40dvh) - 12px - max(env(safe-area-inset-bottom, 0px), var(--android-nav-fallback, 0px)));
		display: flex;
		flex-direction: column;
		border: 1px solid rgb(var(--color-surface-300));
		border-right: 0;
		border-radius: 8px 0 0 8px;
		box-shadow: -4px 6px 18px rgb(0 0 0 / 0.15);
		animation: reading-enter 160ms ease-out;
		overflow: hidden;
		outline: none;
	}
	.reading-tabs { display: flex; flex-shrink: 0; border-bottom: 1px solid rgb(var(--color-surface-300)); }
	button { cursor: pointer; }
	.reading-tabs button, .reading-results button {
		display: grid; place-items: center; width: 46px; height: 44px;
		color: inherit; background: transparent; border: 0;
	}
	.reading-tabs button.active { color: rgb(var(--color-on-primary)); background: rgb(var(--color-primary-500)); }
	.reading-tabs .reading-close { margin-left: auto; }
	.reading-search { padding: 12px 16px; overflow: auto; }
	label { display: block; font-size: 13px; font-weight: 600; margin-bottom: 8px; }
	input {
		width: 100%; min-width: 0; box-sizing: border-box; padding: 10px;
		border: 1px solid rgb(var(--color-surface-400)); border-radius: 4px;
		background: transparent; color: inherit; font: inherit; font-size: 16px;
		caret-color: rgb(var(--color-primary-500));
	}
	input::placeholder { color: rgb(var(--color-surface-600)); opacity: 1; }
	.reading-results { display: flex; align-items: center; padding-top: 4px; }
	.reading-results span { flex: 1; font-size: 13px; }
	button:disabled { opacity: 0.4; cursor: default; }
	.reading-headings { overflow-y: auto; overscroll-behavior: contain; }
	.reading-headings button { display: block; width: 100%; padding: 12px 16px; text-align: left; font: inherit; font-size: 14px; line-height: 1.4; background: transparent; color: inherit; border: 0; overflow-wrap: anywhere; }
	.reading-headings p { padding: 16px; margin: 0; font-size: 14px; }
	button:hover:not(:disabled):not(.active) { background: rgb(var(--color-surface-200)); }
	button:focus-visible, input:focus-visible { outline: 2px solid rgb(var(--color-primary-500)); outline-offset: -2px; }
	:global(.preview-pane h1), :global(.preview-pane h2), :global(.preview-pane h3), :global(.preview-pane h4), :global(.preview-pane h5), :global(.preview-pane h6), :global(.preview-pane p), :global(.preview-pane li) { scroll-margin-top: 16px; }
	:global(::highlight(daylight-reading-find)) { background-color: rgb(var(--color-primary-200)); color: rgb(var(--color-primary-950)); }
	:global(::highlight(daylight-reading-current)) { background-color: rgb(var(--color-primary-500)); color: rgb(var(--color-on-primary)); }
	:global([data-mode='dark']) .reading-handle, :global([data-mode='dark']) .reading-drawer { background: rgb(var(--color-surface-900)); color: rgb(var(--color-surface-100)); border-color: rgb(var(--color-surface-600)); }
	:global([data-mode='dark']) .reading-tabs { border-color: rgb(var(--color-surface-600)); }
	:global([data-mode='dark']) input { border-color: rgb(var(--color-surface-500)); }
	:global([data-mode='dark']) input::placeholder { color: rgb(var(--color-surface-300)); }
	:global([data-mode='dark']) button:hover:not(:disabled):not(.active) { background: rgb(var(--color-surface-700)); }
	@keyframes reading-enter { from { transform: translateX(100%); } to { transform: translateX(0); } }
	@media (prefers-reduced-motion: reduce) { .reading-drawer { animation: none; } }
</style>
