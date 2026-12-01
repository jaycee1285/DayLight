/**
 * Client for the shared Rust engine (crates/daylight-core via daylight-protocol).
 *
 * Every task/habit write goes through here (option B, 2026-11-28): targeted
 * patches that keep unknown YAML keys, comments and body bytes; freshness
 * checks; verified readback. TypeScript never serializes a task file.
 */
import { getTasksDir } from '$lib/storage/markdown-storage';
import { getTodayDate } from '$lib/domain/task';

const PROTOCOL = 1;

export interface CoreErrorDetail {
	kind: string;
	message: string;
	[key: string]: unknown;
}

export class CoreError extends Error {
	readonly detail: CoreErrorDetail;
	constructor(detail: CoreErrorDetail) {
		super(detail.message);
		this.name = 'CoreError';
		this.detail = detail;
	}
}

export interface DocumentInfo {
	id: string;
	filename: string;
	revision: number;
	state: string;
	undo_id: number | null;
}

/** Result of `apply`, `replace_raw` and `rename`: the saved document's new bytes. */
export interface SavedDocument {
	document: DocumentInfo | null;
	raw?: string;
	publication_warning?: string | null;
}

/** RFC 3339 local timestamp with offset, e.g. 2026-11-28T09:15:00-05:00. */
export function localTimestamp(date = new Date()): string {
	const pad = (value: number) => String(Math.trunc(Math.abs(value))).padStart(2, '0');
	const offset = -date.getTimezoneOffset();
	const sign = offset >= 0 ? '+' : '-';
	return (
		`${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}` +
		`T${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}` +
		`${sign}${pad(offset / 60)}:${pad(offset % 60)}`
	);
}

export async function coreCall<T = unknown>(request: Record<string, unknown>): Promise<T> {
	const { invoke } = await import('@tauri-apps/api/core');
	const tasksDir = await getTasksDir();
	const payload = {
		version: PROTOCOL,
		today: getTodayDate(),
		timestamp: localTimestamp(),
		...request
	};
	const text = await invoke<string>('core_call', {
		tasksDir,
		request: JSON.stringify(payload)
	});
	const response = JSON.parse(text) as
		| { ok: true; result: T }
		| { ok: false; error: CoreErrorDetail };
	if (!response.ok) throw new CoreError(response.error);
	return response.result;
}

/** Semantic command on one document; returns its verified new bytes. */
export function apply(id: string, command: Record<string, unknown>): Promise<SavedDocument> {
	return coreCall<SavedDocument>({ op: 'apply', id, command });
}

export async function readDocument(id: string): Promise<string> {
	const result = await coreCall<{ raw: string }>({ op: 'document', id });
	return result.raw;
}
