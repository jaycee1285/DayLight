/**
 * Markdown Store
 *
 * Svelte 5 runes-based store for markdown task storage.
 * Uses the Bases-compatible view system for grouping and sorting.
 *
 * Writes: every task/habit mutation goes through the shared Rust engine
 * (`$lib/core/client`, option B 2026-11-28). This file only parses the engine's
 * verified bytes for display; it never serializes or writes a task file.
 */

import type { TaskFrontmatter } from '$lib/storage/frontmatter';
import { generateTaskFilename } from '$lib/storage/markdown-storage';
import { waitForTauriReady } from '$lib/platform/tauri';
import { parseMarkdown, recurrenceToRRule } from '$lib/storage/frontmatter';
import { apply, coreCall, CoreError, readDocument, type SavedDocument } from '$lib/core/client';
import {
	createViewTasks,
	getTasksForDate,
	getCompletedTasksForDate,
	getOverdueTasks,
	getAllTags,
	getAllContexts,
	getAllProjects,
	filterByProject,
	filterIncomplete,
	type ViewTask,
	type GroupedView
} from '$lib/services/ViewService';
import { getTodayDate } from '$lib/domain/task';
import { type Recurrence } from '$lib/domain/recurrence';
import { getTasksDir } from '$lib/storage/markdown-storage';

/**
 * Store state
 */
let taskFiles = $state<Map<string, { frontmatter: TaskFrontmatter; body: string }>>(new Map());
let selectedDate = $state<string>(getTodayDate());
let isLoading = $state<boolean>(false);
let hasUnsavedChanges = $state<boolean>(false);
let loadErrors = $state<Array<{ filename: string; message: string }>>([]);

/**
 * Derived computed values - using $derived for proper reactivity
 */
const derivedViewTasks = $derived(createViewTasks(taskFiles, selectedDate));

/**
 * Engine projection (option B step B5, 2026-11-28). The engine decides which
 * rows exist for the selected day, their group/order, completion and minutes,
 * and every habit state/statistic. TypeScript attaches each row's parsed file
 * for display only. The TS grouping below is used solely for first paint
 * (day snapshot) until the engine's first projection arrives.
 */
interface ProjectedRow {
	id: string;
	filename: string;
	title: string;
	instance_date: string | null;
	group: 'Past' | 'Now' | 'Upcoming' | 'Wrapped';
	effective_date: string | null;
	completed: boolean;
	minutes: number;
	moved: boolean;
}
export interface ProjectedHabit {
	filename: string;
	value: number | null;
	completed: boolean;
	rate: number;
}
interface Projection {
	day: string;
	habit_day: string;
	range: HabitRange;
	rows: ProjectedRow[];
	habits: ProjectedHabit[];
	total_minutes: number;
	habit_rate: number;
	issues?: Array<{ filename: string; kind: string; message: string }>;
}
export type HabitRange = 'week' | 'month' | 'all';

let projection = $state<Projection | null>(null);
let habitQuery = $state<{ day: string; range: HabitRange }>({ day: getTodayDate(), range: 'week' });
let projectionGeneration = 0;
let projectionTimer: ReturnType<typeof setTimeout> | null = null;

function scheduleProjection(query: { day: string; habit_day: string; range: HabitRange }): void {
	if (projectionTimer) clearTimeout(projectionTimer);
	projectionTimer = setTimeout(async () => {
		projectionTimer = null;
		const generation = ++projectionGeneration;
		try {
			const result = await coreCall<Omit<Projection, 'range'>>({ op: 'snapshot', ...query });
			// A newer request supersedes this one; never publish out of order.
			if (generation !== projectionGeneration) return;
			projection = { ...result, range: query.range };
			// Files the app cannot show (parse/identity problems), for the Today
			// banner. Warnings and set-aside conflict copies are not errors.
			loadErrors = (result.issues ?? [])
				.filter((issue) => !['Warning', 'ConflictCopy'].includes(issue.kind))
				.map((issue) => ({ filename: issue.filename, message: issue.message }));
		} catch (error) {
			console.warn('[core] projection failed; keeping previous view', error);
		}
	}, 30);
}

$effect.root(() => {
	$effect(() => {
		void taskFiles; // every load/mutation republishes the map
		const query = { day: selectedDate, habit_day: habitQuery.day, range: habitQuery.range };
		if (loaded) scheduleProjection(query);
	});
});

function viewTaskFromRow(row: ProjectedRow): ViewTask | null {
	const file = taskFiles.get(row.filename);
	if (!file) return null;
	// Badge minutes = minutes logged on the projected day (engine), never the
	// entry's lifetime total (John, 2026-11-28: "the day's count of minutes").
	const totalTimeTracked = row.minutes;
	return {
		filename: row.filename,
		title: row.title,
		frontmatter: file.frontmatter,
		body: file.body,
		dateGroup: row.group,
		urgencyScore: 0,
		isActiveToday: row.group === 'Now',
		hasPastUncompleted: row.group === 'Past',
		totalTimeTracked,
		timeTrackedToday: row.minutes,
		instanceDate: row.instance_date,
		effectiveDate: row.effective_date
	};
}

// Groups come only from the engine (B7, 2026-11-28: the TypeScript fallback
// grouping is retired). First paint supplies a projection immediately; another
// selected day shows empty until its projection arrives (~tens of ms).
const derivedGroupedView = $derived.by((): GroupedView => {
	const grouped: GroupedView = { past: [], now: [], upcoming: [], wrapped: [] };
	if (!projection || projection.day !== selectedDate) return grouped;
	const key = { Past: 'past', Now: 'now', Upcoming: 'upcoming', Wrapped: 'wrapped' } as const;
	for (const row of projection.rows) {
		const task = viewTaskFromRow(row);
		if (task) grouped[key[row.group]].push(task);
	}
	return grouped; // engine order is authoritative
});

const derivedHabits = $derived.by(() => {
	if (!projection || projection.habit_day !== habitQuery.day || projection.range !== habitQuery.range) {
		return null;
	}
	return {
		byFilename: new Map(projection.habits.map((habit) => [habit.filename, habit])),
		overallRate: projection.habit_rate
	};
});

/**
 * Calendar projection (B5b, 2026-11-28): which tasks fall on each day of the
 * visible week/month comes from the engine, using the same RRULE dialect as
 * Today. Before today it shows only real history, never invented missed days.
 */
interface CalendarEntry {
	filename: string;
	title: string;
	instance_date: string | null;
	completed: boolean;
	habit: boolean;
	/** Minutes logged on this calendar day. */
	minutes: number;
}
let calendarRange = $state<{ start: string; end: string } | null>(null);
let calendarDays = $state<{ start: string; end: string; days: Map<string, CalendarEntry[]> } | null>(
	null
);
let calendarGeneration = 0;

$effect.root(() => {
	$effect(() => {
		void taskFiles;
		const range = calendarRange;
		if (!loaded || !range) return;
		const generation = ++calendarGeneration;
		coreCall<{ days: Array<{ day: string; entries: CalendarEntry[] }> }>({ op: 'calendar', ...range })
			.then((result) => {
				if (generation !== calendarGeneration) return;
				calendarDays = {
					...range,
					days: new Map(result.days.map((day) => [day.day, day.entries]))
				};
			})
			.catch((error) => console.warn('[core] calendar failed; keeping previous view', error));
	});
});

export function setCalendarRange(start: string, end: string): void {
	if (calendarRange?.start !== start || calendarRange?.end !== end) calendarRange = { start, end };
}

/** Open (not completed) non-habit tasks on `date`, or null before the engine answers. */
function calendarTasksFor(date: string): ViewTask[] | null {
	const entries = calendarDays?.days.get(date);
	if (!entries) return null;
	const tasks: ViewTask[] = [];
	for (const entry of entries) {
		if (entry.habit || entry.completed) continue; // the calendar never showed completed work
		const task = viewTaskFromRow({
			id: entry.filename,
			filename: entry.filename,
			title: entry.title,
			instance_date: entry.instance_date,
			group: date < getTodayDate() ? 'Past' : date === getTodayDate() ? 'Now' : 'Upcoming',
			effective_date: date,
			completed: false,
			minutes: entry.minutes,
			moved: Boolean(entry.instance_date && entry.instance_date !== date)
		});
		if (task) tasks.push(task);
	}
	return tasks;
}

/** Habits page selects which day it logs against and the stats range. */
export function setHabitQuery(day: string, range: HabitRange): void {
	if (habitQuery.day !== day || habitQuery.range !== range) habitQuery = { day, range };
}
const derivedAllTags = $derived(getAllTags(derivedViewTasks));
const derivedAllContexts = $derived(getAllContexts(derivedViewTasks));
const derivedAllProjects = $derived(getAllProjects(derivedViewTasks));

/** Parse raw engine documents into the display map (read-only parse). */
function parseDocuments(
	documents: Array<{ filename: string; raw: string }>
): Map<string, { frontmatter: TaskFrontmatter; body: string }> {
	const files = new Map<string, { frontmatter: TaskFrontmatter; body: string }>();
	for (const { filename, raw } of documents) {
		const parsed = parseMarkdown(raw);
		if (parsed) files.set(filename, { frontmatter: parsed.frontmatter, body: parsed.body });
	}
	return files;
}

/**
 * Load lifecycle (2026-11-27, John: "the list should never delay"; moved into
 * the crate as C8 on 2026-11-28).
 *
 * - The vault loads ONCE per app session. Routes call initializeMarkdownStore()
 *   on mount; after the first load that is a no-op, so switching screens never
 *   reloads.
 * - First paint is the engine's own cache (protocol `first_paint_load`). It holds
 *   the day snapshot (groups, order, habits) plus the raw files its rows need,
 *   kept in the app's local data dir and keyed by local date and vault. It shows
 *   immediately, with no TypeScript grouping. A new day or another folder misses.
 * - The full load is the engine's `documents` after `maintain_today`. It runs
 *   in the background and swaps in once, without blanking.
 * - Mutations call ready() first, so nothing is computed from cached data that
 *   Syncthing may have superseded.
 * - Explicit refresh (pull-to-refresh, app foreground) passes { force: true }.
 */
let loaded = false;
let inFlight: Promise<void> | null = null;

interface FirstPaint {
	snapshot: Omit<Projection, 'range'>;
	documents: Array<{ filename: string; raw: string }>;
}

async function cacheDir(): Promise<string> {
	const { appLocalDataDir } = await import('@tauri-apps/api/path');
	return appLocalDataDir();
}

/** Resolves once any in-flight load has finished. Mutations await this. */
async function ready(): Promise<void> {
	if (inFlight) await inFlight;
}

export function initializeMarkdownStore(options: { force?: boolean } = {}): Promise<void> {
	if (inFlight) return inFlight;
	if (loaded && !options.force) return Promise.resolve();
	inFlight = startLoad(options.force ?? false).finally(() => {
		inFlight = null;
	});
	return inFlight;
}

async function startLoad(force: boolean): Promise<void> {
	if (!(await waitForTauriReady({ maxAttempts: 0, delayMs: 200 }))) {
		taskFiles = new Map();
		loadErrors = [];
		isLoading = false;
		return;
	}
	// Already showing data (a refresh): keep it on screen and swap once at the end.
	if (force || taskFiles.size > 0) return runLoad(true);
	if (await paintFromSnapshot()) return runLoad(true);
	return runLoad(false);
}

async function paintFromSnapshot(): Promise<boolean> {
	try {
		const stored = await coreCall<FirstPaint | null>({
			op: 'first_paint_load',
			cache_dir: await cacheDir(),
			vault: await getTasksDir()
		});
		if (!stored) return false;
		taskFiles = parseDocuments(stored.documents);
		// Engine groups and habits straight away; the full projection replaces it.
		projection = { ...stored.snapshot, range: 'week' };
		isLoading = false;
		return true;
	} catch (error) {
		console.warn('[first-paint] unreadable, loading normally', error);
		return false;
	}
}

let snapshotTimer: ReturnType<typeof setTimeout> | null = null;

/** Refresh the engine's first-paint cache shortly after the working set changes. */
function scheduleSnapshotWrite(): void {
	if (!loaded) return;
	if (snapshotTimer) clearTimeout(snapshotTimer);
	snapshotTimer = setTimeout(() => {
		snapshotTimer = null;
		void writeSnapshot();
	}, 1000);
}

async function writeSnapshot(): Promise<void> {
	try {
		const today = getTodayDate();
		await coreCall({
			op: 'first_paint_save',
			cache_dir: await cacheDir(),
			vault: await getTasksDir(),
			day: today,
			habit_day: today,
			range: 'week'
		});
	} catch (error) {
		console.warn('[first-paint] save failed', error);
	}
}

$effect.root(() => {
	$effect(() => {
		void taskFiles; // track every replacement of the map (load, mutation, rollover)
		scheduleSnapshotWrite();
	});
});

/**
 * Full load through the engine. `maintain_today` refreshes the engine from disk
 * and materializes only today's recurring work. `documents` then returns every
 * eligible file's verified bytes, which are parsed once for display. With first
 * paint on screen (`background`), the swap happens once at the end.
 */
async function runLoad(background: boolean): Promise<void> {
	if (!background) {
		isLoading = true;
		loadErrors = [];
	}

	try {
		await maintainToday();
		const result = await coreCall<{
			documents: Array<{ document: { filename: string }; raw: string }>;
		}>({ op: 'documents' });
		loaded = true;
		taskFiles = parseDocuments(
			result.documents.map((entry) => ({ filename: entry.document.filename, raw: entry.raw }))
		);
	} catch (error) {
		loadErrors = [{
			filename: 'store',
			message: error instanceof Error ? error.message : String(error)
		}];
	} finally {
		isLoading = false;
	}
}

/**
 * Explicit recurrence maintenance through the engine (replaces the old
 * write-every-changed-file pass). Only today's local date; no missed-day
 * backlog; done/cancelled/float work is never materialized. Each file commits
 * independently; files the engine changed are re-read for display.
 */
async function maintainToday(today: string = getTodayDate()): Promise<void> {
	try {
		const report = await coreCall<{
			outcomes: Array<{ id: string; ok: boolean; result?: { document: { filename: string } } }>;
		}>({ op: 'maintain_today', today });
		for (const outcome of report.outcomes) {
			if (!outcome.ok || !outcome.result) continue;
			const filename = outcome.result.document.filename;
			applyRaw(filename, await readDocument(outcome.id));
		}
		const failed = report.outcomes.filter((outcome) => !outcome.ok).length;
		if (failed > 0) reportSaveError(`${failed} recurring file(s) could not be updated for today`);
	} catch (error) {
		reportSaveError(error);
	}
}

/**
 * Materialize today's recurring work (midnight rollover / explicit refresh).
 */
export async function refreshRecurringInstances(
	today: string = getTodayDate()
): Promise<void> {
	await ready();
	await maintainToday(today);
}

/** Publish one document's verified bytes into the display map (parse only). */
function applyRaw(filename: string, raw: string | undefined, replaces?: string): void {
	if (raw === undefined) return;
	const parsed = parseMarkdown(raw);
	const map = new Map(taskFiles);
	if (replaces && replaces !== filename) map.delete(replaces);
	if (parsed) map.set(filename, { frontmatter: parsed.frontmatter, body: parsed.body });
	else map.delete(filename);
	taskFiles = map;
}

/** Last failed save, shown by the layout until dismissed. Never silent. */
let saveError = $state<string | null>(null);

export function reportSaveError(error: unknown): void {
	const message = error instanceof Error ? error.message : String(error);
	console.error('[core] save failed', error);
	saveError = message;
}

export function dismissSaveError(): void {
	saveError = null;
}

/** Run one semantic command and publish the result; errors are reported. */
async function run(filename: string, command: Record<string, unknown>): Promise<boolean> {
	try {
		const saved = await apply(filename, command);
		applyRaw(saved.document?.filename ?? filename, saved.raw);
		return true;
	} catch (error) {
		reportSaveError(error);
		return false;
	}
}

/** Re-read a document after a create/reuse; returns its filename. */
async function publishCreated(result: {
	document: { id: string; filename: string } | null;
	publication_warning?: string | null;
}): Promise<string | null> {
	if (result.publication_warning) reportSaveError(result.publication_warning);
	if (!result.document) return null;
	applyRaw(result.document.filename, await readDocument(result.document.id));
	return result.document.filename;
}

/**
 * Create derived view tasks
 */
function getViewTasks(): ViewTask[] {
	return createViewTasks(taskFiles, selectedDate);
}


/**
 * Add a new task, or reschedule existing task with same title
 *
 * If a task with the same title already exists (non-recurring),
 * we reschedule it instead of creating a duplicate.
 */
export async function addTask(
	title: string,
	options: {
		tags?: string[];
		contexts?: string[];
		projects?: string[];
		scheduled?: string;
		due?: string;
		startTime?: string;
		plannedDuration?: number;
		priority?: 'none' | 'low' | 'normal' | 'high';
		status?: 'open' | 'float';
	} = {}
): Promise<string> {
	await ready();
	// The engine owns create-or-reuse: an existing one-off with this title is
	// reactivated (supplied dates, merged tags/projects, history/body kept); a
	// title held by a recurring task or habit is a conflict, never a fork.
	try {
		const result = await coreCall<Parameters<typeof publishCreated>[0]>({
			op: 'add_task',
			title,
			scheduled: options.scheduled ?? null,
			due: options.due ?? null,
			floating: options.status === 'float',
			tags: options.tags ?? [],
			contexts: options.contexts ?? [],
			projects: options.projects ?? [],
			start_time: options.startTime ?? null,
			planned_duration: options.plannedDuration ?? null,
			priority: options.priority ?? null
		});
		return (await publishCreated(result)) ?? generateTaskFilename(title);
	} catch (error) {
		reportSaveError(error);
		throw error;
	}
}

/**
 * Add a recurring task
 */
export async function addRecurringTask(
	title: string,
	recurrence: Recurrence,
	options: {
		tags?: string[];
		contexts?: string[];
		projects?: string[];
		priority?: 'none' | 'low' | 'normal' | 'high';
	} = {}
): Promise<string> {
	await ready();
	// The engine schedules the first occurrence on/after today and activates
	// today when it is one.
	try {
		const result = await coreCall<Parameters<typeof publishCreated>[0]>({
			op: 'add_task',
			title,
			recurrence: recurrenceToRRule(recurrence),
			tags: options.tags ?? [],
			contexts: options.contexts ?? [],
			projects: options.projects ?? [],
			priority: options.priority ?? null
		});
		return (await publishCreated(result)) ?? generateTaskFilename(title);
	} catch (error) {
		reportSaveError(error);
		throw error;
	}
}

/**
 * Add a new habit (daily recurring by default, or weekly with target days)
 */
export async function addHabit(
	title: string,
	options: {
		habit_type: 'check' | 'target' | 'limit';
		habit_goal?: number;
		habit_unit?: string;
		times_per_week?: number; // 1-7, creates weekly recurrence with that many days
	}
): Promise<string> {
	await ready();
	// Daily recurrence plus a separate weekly target (7 normalizes to daily).
	// An existing title is a conflict: creation never resets a habit's history.
	try {
		const result = await coreCall<Parameters<typeof publishCreated>[0]>({
			op: 'add_habit',
			title,
			kind: options.habit_type,
			goal: options.habit_type === 'check' ? null : (options.habit_goal ?? null),
			unit: options.habit_unit?.trim() ? options.habit_unit.trim() : null,
			target_days_per_week: options.times_per_week ?? null
		});
		return (await publishCreated(result)) ?? generateTaskFilename(title);
	} catch (error) {
		reportSaveError(error);
		throw error;
	}
}

/**
 * Edit task metadata. Only the fields passed change; `null` clears (removes the
 * key). Labels exclude the `task`/`habit` role tag, which the engine keeps.
 * `recurrence`: an RRULE string sets it, `null` removes it, absent keeps it.
 */
export async function editTaskDetails(
	filename: string,
	edit: {
		tags?: string[];
		contexts?: string[];
		projects?: string[];
		body?: string;
		recurrence?: string | null;
	}
): Promise<boolean> {
	await ready();
	const { recurrence, ...fields } = edit;
	const command: Record<string, unknown> = { kind: 'edit' };
	if (fields.tags) command.tags = fields.tags.filter((tag) => tag !== 'task' && tag !== 'habit');
	if (fields.contexts) command.contexts = fields.contexts;
	if (fields.projects) command.projects = fields.projects;
	if (fields.body !== undefined) command.body = fields.body;
	if (!(await run(filename, command))) return false;
	if (recurrence !== undefined) {
		return run(filename, { kind: 'set_recurrence', rule: recurrence, day: getTodayDate() });
	}
	return true;
}

/** Put a task on a day as plain open work (planner drop / schedule picker). */
export async function scheduleTask(filename: string, day: string): Promise<void> {
	await ready();
	await run(filename, {
		kind: 'edit',
		floating: false,
		scheduled: day,
		start_time: null,
		planned_duration: null
	});
}

/** Habit settings and notes. Recorded entries and history are untouched. */
export async function editHabitSettings(
	filename: string,
	settings: {
		kind: 'check' | 'target' | 'limit';
		goal: number | null;
		unit: string | null;
		timesPerWeek: number;
		body: string;
	}
): Promise<boolean> {
	await ready();
	const ok = await run(filename, {
		kind: 'edit_habit',
		habit_kind: settings.kind,
		goal: settings.kind === 'check' ? null : settings.goal,
		unit: settings.unit,
		target_days_per_week: settings.timesPerWeek
	});
	return ok && run(filename, { kind: 'edit', body: settings.body });
}

/**
 * Editor save for a task file: the user's own text, written only if the file
 * still holds `expected` (what the editor opened). A newer file is never
 * overwritten; the caller must reload. Throws on refusal.
 */
export async function saveTaskRaw(filename: string, expected: string, raw: string): Promise<void> {
	await ready();
	const saved = await coreCall<SavedDocument>({ op: 'replace_raw', id: filename, expected, raw });
	applyRaw(saved.document?.filename ?? filename, saved.raw);
}

/**
 * Delete a task outright (no trash: Syncthing versioning is the backup).
 */
export async function deleteTask(filename: string): Promise<void> {
	await ready();
	try {
		await coreCall({ op: 'delete', id: filename });
		const newMap = new Map(taskFiles);
		newMap.delete(filename);
		taskFiles = newMap;
	} catch (error) {
		reportSaveError(error);
	}
}

/**
 * Rename a task (change its title/filename)
 *
 * @returns Object with success status and optional error message
 */
export async function renameTask(
	oldFilename: string,
	newTitle: string
): Promise<{ success: boolean; error?: string; newFilename?: string }> {
	await ready();
	if (!taskFiles.get(oldFilename)) {
		return { success: false, error: 'Task not found' };
	}
	if (generateTaskFilename(newTitle) === oldFilename) {
		return { success: true, newFilename: oldFilename };
	}
	try {
		// Exact bytes move to the new name; a title already taken is refused.
		const renamed = await coreCall<SavedDocument>({ op: 'rename', id: oldFilename, title: newTitle });
		if (renamed.publication_warning) reportSaveError(renamed.publication_warning);
		const newFilename = renamed.document?.filename;
		if (!newFilename) return { success: false, error: 'Renamed, but refresh before editing again' };
		applyRaw(newFilename, renamed.raw, oldFilename);
		return { success: true, newFilename };
	} catch (error) {
		const message =
			error instanceof CoreError && error.detail.kind === 'engine' && /conflict/i.test(error.message)
				? 'A task with that name already exists'
				: error instanceof Error
					? error.message
					: String(error);
		return { success: false, error: message };
	}
}

/**
 * Mark a task as complete
 *
 * All tasks (recurring or not) add to complete_instances.
 * Tasks are never marked 'done' - they're activity buckets that accumulate instances.
 */
export async function markTaskComplete(
	filename: string,
	date: string = getTodayDate()
): Promise<void> {
	await ready();
	await run(filename, { kind: 'complete', date });
}

/**
 * Mark a task as incomplete
 *
 * Removes the date from complete_instances.
 */
export async function markTaskIncomplete(
	filename: string,
	date: string = getTodayDate()
): Promise<void> {
	await ready();
	// Durable: works after restart. Recurring rows reopen only this occurrence.
	await run(filename, { kind: 'uncomplete', date });
}

/**
 * Reschedule a one-off task to a new day.
 */
export async function rescheduleTask(filename: string, newDate: string): Promise<void> {
	await ready();
	await run(filename, { kind: 'move', instance_date: null, target: newDate });
}

/**
 * Move one recurring occurrence. A resolved occurrence reopens (only that one);
 * the rule and every other completion/skip stay. One-offs move as a whole.
 */
export async function rescheduleInstance(
	filename: string,
	instanceDate: string,
	newDate: string
): Promise<void> {
	await ready();
	const recurring = Boolean(taskFiles.get(filename)?.frontmatter.recurrence);
	await run(filename, {
		kind: 'move',
		instance_date: recurring ? instanceDate : null,
		target: newDate
	});
}

/**
 * Update a task's time block (for weekly planner drag/resize). `null` clears.
 */
export async function updateTaskTimeBlock(
	filename: string,
	scheduled: string,
	startTime: string | null,
	plannedDuration: number | null
): Promise<void> {
	await ready();
	await run(filename, {
		kind: 'edit',
		scheduled,
		start_time: startTime,
		planned_duration: plannedDuration
	});
}

/**
 * Log a time session on a chosen day (repeat calls add separate sessions).
 */
export async function logTime(
	filename: string,
	date: string,
	minutes: number,
	note?: string
): Promise<void> {
	await ready();
	await run(filename, { kind: 'append_time', date, minutes, note: note || null });
}

/**
 * Record a numeric habit value for a day. The entry is the truth for
 * target/limit completion; completion ledgers are not rewritten. A value of 0
 * is data (a met limit), distinct from `clearHabitEntry`.
 */
export async function logHabitEntry(filename: string, date: string, value: number): Promise<void> {
	await ready();
	await run(filename, { kind: 'habit_value', date, value });
}

/** Remove a day's numeric habit value (absent, not zero). */
export async function clearHabitEntry(filename: string, date: string): Promise<void> {
	await ready();
	await run(filename, { kind: 'habit_clear', date });
}

/**
 * Set selected date
 */
export function setSelectedDate(date: string): void {
	selectedDate = date;
}

/**
 * Export store for reactive access
 */
export const markdownStore = {
	// Getters for reactive state
	get isLoading() { return isLoading; },
	get hasUnsavedChanges() { return hasUnsavedChanges; },
	get loadErrors() { return loadErrors; },
	get saveError() { return saveError; },
	/** Engine calendar tasks for a visible day; null until ready (use TS fallback). */
	calendarTasksFor,
	/** Engine habit states/stats for the current habit query; null until ready. */
	get habitProjection() { return derivedHabits; },
	/** Engine total minutes logged on the selected day; null until ready. */
	get dayTotalMinutes() {
		return projection && projection.day === selectedDate ? projection.total_minutes : null;
	},
	get selectedDate() { return selectedDate; },

	// Derived data (use $derived values for proper reactivity)
	get viewTasks() { return derivedViewTasks; },
	get groupedView() { return derivedGroupedView; },
	get allTags() { return derivedAllTags; },
	get allContexts() { return derivedAllContexts; },
	get allProjects() { return derivedAllProjects; },

	// Tasks for selected date
	get tasksForSelectedDate() {
		return getTasksForDate(getViewTasks(), selectedDate);
	},
	get completedForSelectedDate() {
		return getCompletedTasksForDate(getViewTasks(), selectedDate);
	},
	get overdueBeforeSelectedDate() {
		return getOverdueTasks(getViewTasks(), selectedDate)
			.filter((t) => {
				const fm = t.frontmatter;
				// Only include if scheduled/due before selected date
				return (fm.scheduled && fm.scheduled < selectedDate) ||
					(fm.due && fm.due < selectedDate);
			});
	},

	// Filter by project
	tasksForProject(project: string) {
		return filterByProject(getViewTasks(), project);
	},

	// Raw file access (for advanced use cases)
	get taskFiles() { return taskFiles; },
	getTaskFile(filename: string) { return taskFiles.get(filename); }
};
