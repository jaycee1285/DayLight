<script lang="ts">
	import {
		getTasksForDate,
		getUnplannedTasksForDates,
		type ViewTask
	} from '$lib/services/ViewService';
	import { updateTask } from '$lib/stores/markdown-store.svelte';
	import IconPlus from '~icons/lucide/plus';
	import IconX from '~icons/lucide/x';

	interface Props {
		weekDays: string[];
		viewTasks: ViewTask[];
		mobile?: boolean;
	}

	let { weekDays, viewTasks, mobile = false }: Props = $props();

	let dragTarget = $state<string | null>(null);
	let activeMobileTab = $state<'days' | 'floats'>('days');
	let expandedDays = $state<Set<string>>(new Set());
	let pickerDay = $state<string | null>(null);

	const tasksByDay = $derived.by(() => {
		const result = new Map<string, ViewTask[]>();
		for (const day of weekDays) {
			result.set(day, getTasksForDate(viewTasks, day));
		}
		return result;
	});
	const floatTasks = $derived(getUnplannedTasksForDates(viewTasks, weekDays));

	function taskName(task: ViewTask): string {
		return task.filename.replace(/\.md$/i, '');
	}

	function formatDayName(dateStr: string): string {
		const d = new Date(dateStr + 'T00:00:00');
		return d.toLocaleDateString('en-US', { weekday: 'short' });
	}

	function formatDayNumber(dateStr: string): string {
		const d = new Date(dateStr + 'T00:00:00');
		return d.getDate().toString();
	}

	function isToday(dateStr: string): boolean {
		const today = new Date();
		const d = new Date(dateStr + 'T00:00:00');
		return d.getDate() === today.getDate() &&
			d.getMonth() === today.getMonth() &&
			d.getFullYear() === today.getFullYear();
	}

	function handleDragOver(e: DragEvent, day: string) {
		e.preventDefault();
		if (e.dataTransfer) {
			e.dataTransfer.dropEffect = 'move';
		}
		dragTarget = day;
	}

	function handleDragLeave(e: DragEvent, day: string) {
		const nextTarget = e.relatedTarget as Node | null;
		if (nextTarget && (e.currentTarget as HTMLElement).contains(nextTarget)) return;
		if (dragTarget === day) dragTarget = null;
	}

	async function handleDrop(e: DragEvent, day: string) {
		e.preventDefault();
		dragTarget = null;

		const filename = e.dataTransfer?.getData('text/plain');
		if (!filename) return;

		await updateTask(filename, {
			status: 'open',
			scheduled: day,
			startTime: null,
			plannedDuration: null
		});
	}

	async function scheduleTask(filename: string, day: string) {
		await updateTask(filename, {
			status: 'open',
			scheduled: day,
			startTime: null,
			plannedDuration: null
		});
		pickerDay = null;
	}

	function toggleDay(day: string) {
		if (expandedDays.has(day)) {
			expandedDays = new Set([...expandedDays].filter((d) => d !== day));
		} else {
			expandedDays = new Set([...expandedDays, day]);
		}
	}

	function openPicker(day: string) {
		pickerDay = pickerDay === day ? null : day;
	}

	function handleHeaderContext(e: MouseEvent, day: string) {
		e.preventDefault();
		openPicker(day);
	}
</script>

{#if mobile}
	<div class="mobile-planner-tabs">
		<button
			type="button"
			class:active={activeMobileTab === 'days'}
			onclick={() => (activeMobileTab = 'days')}
		>
			Days
		</button>
		<button
			type="button"
			class:active={activeMobileTab === 'floats'}
			onclick={() => (activeMobileTab = 'floats')}
		>
			Floats
			{#if floatTasks.length > 0}
				<span>{floatTasks.length}</span>
			{/if}
		</button>
	</div>
{/if}

<div class="planner-week-grid" class:mobile>
	{#each weekDays as day}
		{@const dayTasks = tasksByDay.get(day) ?? []}
		<section
			class="day-column"
			class:today={isToday(day)}
			class:drop-target={dragTarget === day}
			ondragover={(e) => handleDragOver(e, day)}
			ondragleave={(e) => handleDragLeave(e, day)}
			ondrop={(e) => handleDrop(e, day)}
			aria-label="Planner tasks for {formatDayName(day)} {formatDayNumber(day)}"
			hidden={mobile && activeMobileTab !== 'days'}
		>
			<header class="day-header">
				<button
					type="button"
					class="day-toggle"
					onclick={() => mobile && toggleDay(day)}
					oncontextmenu={(e) => handleHeaderContext(e, day)}
				>
					{#if mobile}
						<span class="collapse-icon" class:expanded={expandedDays.has(day)}>&#x25B6;</span>
					{/if}
					<span>
						<span class="day-name">{formatDayName(day)}</span>
						<span class="day-number">{formatDayNumber(day)}</span>
					</span>
				</button>
				<div class="day-actions">
					{#if dayTasks.length > 0}
						<span class="task-count">{dayTasks.length}</span>
					{/if}
					{#if mobile}
						<button
							type="button"
							class="add-float-btn"
							onclick={() => openPicker(day)}
							aria-label="Add float to {formatDayName(day)} {formatDayNumber(day)}"
							title="Add float"
						>
							<IconPlus width="18" height="18" />
						</button>
					{/if}
				</div>
			</header>

			{#if pickerDay === day}
				<div class="float-popover" role="dialog" aria-label="Choose a float task">
					<div class="float-popover-header">
						<span>Floats</span>
						<button
							type="button"
							class="float-popover-close"
							onclick={() => (pickerDay = null)}
							aria-label="Close float picker"
							title="Close"
						>
							<IconX width="16" height="16" />
						</button>
					</div>
					{#if floatTasks.length > 0}
						<div class="float-option-list" role="menu">
							{#each floatTasks as task (task.filename)}
								<button
									type="button"
									class="float-option"
									role="menuitem"
									onclick={() => scheduleTask(task.filename, day)}
								>
									<span>{taskName(task)}</span>
								</button>
							{/each}
						</div>
					{:else}
						<p class="float-popover-empty">No float tasks</p>
					{/if}
				</div>
			{/if}

			{#if !mobile || expandedDays.has(day)}
				<div class="day-task-list">
					{#if dayTasks.length > 0}
						{#each dayTasks as task (task.filename + (task.instanceDate || ''))}
							<div
								class="planner-task-name"
								class:completed={task.instanceDate
									? task.frontmatter.complete_instances.includes(task.instanceDate)
									: task.frontmatter.complete_instances.includes(day)}
							>
								{taskName(task)}
							</div>
						{/each}
					{:else}
						<p class="empty-day">Drop a float here</p>
					{/if}
				</div>
			{/if}
		</section>
	{/each}

	{#if mobile && activeMobileTab === 'floats'}
		<section class="mobile-floats">
			{#if floatTasks.length > 0}
				{#each floatTasks as task (task.filename)}
					<button
						type="button"
						class="planner-task-name draggable-float"
						draggable="true"
						ondragstart={(e) => e.dataTransfer?.setData('text/plain', task.filename)}
					>
						{taskName(task)}
					</button>
				{/each}
			{:else}
				<p class="empty-day">No float tasks</p>
			{/if}
		</section>
	{/if}
</div>

<style>
	.planner-week-grid {
		display: grid;
		grid-template-columns: repeat(7, minmax(140px, 1fr));
		gap: 8px;
		min-width: 0;
		overflow-x: auto;
		padding-bottom: 4px;
	}

	.mobile-planner-tabs {
		display: flex;
		gap: 4px;
		margin-bottom: 10px;
		padding: 3px;
		border-radius: 8px;
		background-color: rgb(var(--color-hover-bg));
	}

	.mobile-planner-tabs button {
		flex: 1;
		border: 0;
		border-radius: 6px;
		padding: 8px 10px;
		background: transparent;
		color: inherit;
		font-weight: 600;
	}

	.mobile-planner-tabs button.active {
		background-color: rgb(var(--color-surface-50));
	}

	:global([data-mode='dark']) .mobile-planner-tabs button.active {
		background-color: rgb(var(--color-surface-800));
	}

	.mobile-planner-tabs span {
		margin-left: 6px;
		opacity: 0.7;
	}

	.day-column {
		min-width: 140px;
		min-height: 260px;
		border: 1px solid rgb(var(--color-surface-200));
		border-radius: 8px;
		background-color: rgb(var(--color-surface-50));
		display: flex;
		flex-direction: column;
		overflow: hidden;
		transition: border-color 0.15s, background-color 0.15s;
	}

	:global([data-mode='dark']) .day-column {
		border-color: rgb(var(--color-surface-600));
		background-color: rgb(var(--color-surface-900));
	}

	.day-column.today {
		border-color: rgb(var(--color-primary-400));
	}

	.day-column.drop-target {
		border-color: rgb(var(--color-primary-500));
		background-color: rgb(var(--color-primary-50));
	}

	:global([data-mode='dark']) .day-column.drop-target {
		background-color: rgb(var(--color-primary-900) / 0.18);
	}

	.day-header {
		display: flex;
		align-items: flex-start;
		justify-content: space-between;
		gap: 8px;
		padding: 10px;
		border-bottom: 1px solid rgb(var(--color-surface-200));
		background-color: rgb(var(--color-surface-100));
	}

	.day-toggle {
		display: flex;
		align-items: center;
		gap: 8px;
		min-width: 0;
		padding: 0;
		border: 0;
		background: transparent;
		color: inherit;
		text-align: left;
	}

	.collapse-icon {
		font-size: 0.625rem;
		opacity: 0.7;
		transition: transform 0.15s;
	}

	.collapse-icon.expanded {
		transform: rotate(90deg);
	}

	.day-actions {
		display: flex;
		align-items: center;
		gap: 6px;
	}

	.add-float-btn {
		width: 2rem;
		height: 2rem;
		border: none;
		border-radius: 0.5rem;
		background-color: rgb(var(--color-surface-100));
		color: rgb(var(--body-text-color));
		display: flex;
		align-items: center;
		justify-content: center;
		cursor: pointer;
		transition: background-color 0.15s, transform 0.1s;
	}

	:global([data-mode='dark']) .add-float-btn {
		background-color: rgb(var(--color-surface-700));
	}

	.add-float-btn:hover {
		background-color: rgb(var(--color-primary-100));
		transform: scale(1.05);
	}

	:global([data-mode='dark']) .add-float-btn:hover {
		background-color: rgb(var(--color-primary-900));
	}

	.add-float-btn:active {
		transform: scale(0.95);
	}

	:global([data-mode='dark']) .day-header {
		border-bottom-color: rgb(var(--color-surface-700));
		background-color: rgb(var(--color-surface-800));
	}

	.day-name {
		font-size: 0.75rem;
		font-weight: 600;
		opacity: 0.7;
		text-transform: uppercase;
	}

	.day-number {
		font-size: 1.125rem;
		font-weight: 700;
		line-height: 1.2;
	}

	.task-count {
		font-size: 0.6875rem;
		line-height: 1;
		padding: 4px 6px;
		border-radius: 9999px;
		background-color: rgb(var(--color-surface-200));
	}

	:global([data-mode='dark']) .task-count {
		background-color: rgb(var(--color-surface-700));
	}

	.day-task-list {
		display: flex;
		flex-direction: column;
		gap: 4px;
		padding: 8px;
		flex: 1;
		min-height: 0;
		overflow-y: auto;
	}

	.planner-task-name {
		border-radius: 4px;
		padding: 3px 5px;
		background-color: rgb(var(--color-primary-100));
		font-size: 0.75rem;
		line-height: 1.2;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}

	:global([data-mode='dark']) .planner-task-name {
		background-color: rgb(var(--color-primary-900) / 0.35);
	}

	.planner-task-name.completed {
		text-decoration: line-through;
		opacity: 0.55;
	}

	.float-popover {
		margin: 8px;
		border: 1px solid rgb(var(--color-surface-200));
		border-radius: 0.75rem;
		background-color: rgb(var(--color-surface-50));
		color: rgb(var(--body-text-color));
		box-shadow: 0 10px 40px rgb(var(--color-shadow) / 0.2);
		overflow: hidden;
	}

	:global([data-mode='dark']) .float-popover {
		border-color: rgb(var(--color-surface-600));
		background-color: rgb(var(--color-surface-800));
	}

	.float-popover-header {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 8px;
		padding: 8px;
		border-bottom: 1px solid rgb(var(--color-surface-200));
		font-size: 0.75rem;
		font-weight: 700;
		text-transform: uppercase;
		letter-spacing: 0.04em;
		opacity: 0.8;
	}

	:global([data-mode='dark']) .float-popover-header {
		border-bottom-color: rgb(var(--color-surface-700));
	}

	.float-popover-close {
		width: 2rem;
		height: 2rem;
		border: 0;
		border-radius: 0.5rem;
		background-color: rgb(var(--color-surface-100));
		color: rgb(var(--body-text-color));
		display: flex;
		align-items: center;
		justify-content: center;
		cursor: pointer;
		transition: background-color 0.15s, transform 0.1s;
	}

	:global([data-mode='dark']) .float-popover-close {
		background-color: rgb(var(--color-surface-700));
	}

	.float-popover-close:hover {
		background-color: rgb(var(--color-hover-bg));
		transform: scale(1.05);
	}

	:global([data-mode='dark']) .float-popover-close:hover {
		background-color: rgb(var(--color-hover-bg-strong));
	}

	.float-popover-close:active {
		transform: scale(0.95);
	}

	.float-option-list {
		display: flex;
		flex-direction: column;
		max-height: 240px;
		overflow-y: auto;
		padding: 4px;
	}

	.float-option {
		width: 100%;
		border: 0;
		border-radius: 6px;
		padding: 0.75rem 1rem;
		background: none;
		color: rgb(var(--body-text-color));
		text-align: left;
		font-size: 0.9375rem;
		line-height: 1.25;
		cursor: pointer;
		transition: background-color 0.15s;
	}

	.float-option:hover,
	.float-option:focus-visible {
		background-color: rgb(var(--color-surface-100));
		outline: none;
	}

	:global([data-mode='dark']) .float-option:hover,
	:global([data-mode='dark']) .float-option:focus-visible {
		background-color: rgb(var(--color-hover-bg-strong));
	}

	.float-popover-empty {
		margin: 0;
		padding: 16px 10px;
		text-align: center;
		font-size: 0.8125rem;
		opacity: 0.55;
	}

	.mobile-floats {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}

	.draggable-float {
		border: 0;
		color: inherit;
		text-align: left;
		cursor: grab;
	}

	.empty-day {
		margin: auto;
		font-size: 0.8125rem;
		opacity: 0.45;
		text-align: center;
	}

	@media (max-width: 1100px) {
		.planner-week-grid {
			grid-template-columns: repeat(7, minmax(180px, 1fr));
		}
	}

	@media (max-width: 767px) {
		.planner-week-grid {
			grid-template-columns: 1fr;
			overflow-x: visible;
		}

		.planner-week-grid.mobile {
			display: flex;
			flex-direction: column;
			gap: 8px;
		}

		.day-column {
			min-width: 0;
			min-height: 0;
		}
	}
</style>
