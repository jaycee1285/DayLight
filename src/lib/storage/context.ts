/**
 * Daily context entries in `<data>/context.md`, one `## YYYY-MM-DD` section per
 * day. Reading and writing go through the Rust core (`daylight_core::context`,
 * CRATE-TASKBOARD C12): only the edited day's section changes, everything else
 * in the file is kept, and saves are freshness-checked with a verified backup.
 */
import { getDataPath } from './storage';
import { formatLocalDate, getTodayDate } from '$lib/domain/task';

/** Normalize to the calendar date key (local day, never UTC). */
export function dateToContextKey(date: string | Date): string {
	if (typeof date === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(date)) return date;
	const value = typeof date === 'string' ? new Date(`${date}T00:00:00`) : date;
	return formatLocalDate(value);
}

async function call<T>(op: 'get' | 'set' | 'dates', date: string | Date, entry?: string): Promise<T> {
	const { invoke } = await import('@tauri-apps/api/core');
	return invoke<T>('context_call', {
		dataDir: await getDataPath(),
		op,
		date: dateToContextKey(date),
		today: getTodayDate(),
		entry: entry ?? null
	});
}

export async function loadContextEntry(date: string | Date): Promise<string> {
	return (await call<{ entry: string }>('get', date)).entry;
}

export async function hasContextEntry(date: string | Date): Promise<boolean> {
	return (await loadContextEntry(date)).trim().length > 0;
}

/** Set (or, when empty, remove) one day's entry. */
export async function saveContextEntry(date: string | Date, entry: string): Promise<void> {
	await call('set', date, entry);
}

/** Days that have an entry. */
export async function loadContextDates(): Promise<string[]> {
	return (await call<{ dates: string[] }>('dates', getTodayDate())).dates;
}
