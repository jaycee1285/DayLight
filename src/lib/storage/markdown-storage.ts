/**
 * Markdown Storage Module (read-only helpers)
 *
 * Task files are read and written by the shared Rust engine (`$lib/core/client`,
 * option B, 2026-11-28). The TypeScript loaders and every disk writer that used
 * to live here (saveTask, deleteTask, saveAllTasks, the conflict archiver, the
 * JSON-to-Markdown migration) were removed in B7 after the switch. What remains:
 * path helpers, the filename rule used to look a title up in the display map,
 * and the reports page's read-only archive reader.
 *
 * File structure:
 *   <data>/
 *   ├── Tasks/      # Individual task markdown files
 *   ├── Imported/   # Archived task files (reports read these)
 *   └── Views/      # Bases view files (managed separately)
 */

import { exists, readDir, readTextFile } from '@tauri-apps/plugin-fs';
import { join } from '@tauri-apps/api/path';

import { parseMarkdown, type TaskFrontmatter } from './frontmatter';
import { getDataPath } from './storage';
import { SYNCTHING_CONFLICT_PATTERN } from './constants';

/**
 * Directory names within the data path
 */
export const DIR_TASKS = 'Tasks';
export const DIR_VIEWS = 'Views';
export const DIR_IMPORTED = 'Imported';

/**
 * Parsed file data for a task
 */
export interface ParsedTaskFile {
	filename: string;
	frontmatter: TaskFrontmatter;
	body: string;
}

/**
 * Get the tasks directory path
 */
export async function getTasksDir(): Promise<string> {
	const dataPath = await getDataPath();
	return join(dataPath, DIR_TASKS);
}

/**
 * Load archived task files from Imported/ directory (read-only, no state tracking)
 * Used by reports for historical time data outside the active Tasks/ window.
 */
export async function loadArchiveFiles(): Promise<ParsedTaskFile[]> {
	const dataPath = await getDataPath();
	const archiveDir = await join(dataPath, DIR_IMPORTED);

	if (!(await exists(archiveDir))) return [];

	const parsedFiles: ParsedTaskFile[] = [];

	try {
		const entries = await readDir(archiveDir);

		for (const entry of entries) {
			if (!entry.isFile || !entry.name.endsWith('.md')) continue;
			if (SYNCTHING_CONFLICT_PATTERN.test(entry.name)) continue;

			try {
				const filePath = await join(archiveDir, entry.name);
				const content = await readTextFile(filePath);
				const parsed = parseMarkdown(content);
				if (!parsed) continue;

				// Only include files that have time entries (skip empty ones for perf)
				if (parsed.frontmatter.timeEntries.length === 0) continue;

				parsedFiles.push({
					filename: entry.name,
					frontmatter: parsed.frontmatter,
					body: parsed.body
				});
			} catch {
				// Skip unreadable archive files silently
			}
		}
	} catch {
		// Imported/ missing or unreadable — not an error
	}

	return parsedFiles;
}

/**
 * Generate a safe filename from task title (the display-map key for a title).
 * The engine owns real naming and duplicate checks; this only finds a file.
 */
export function generateTaskFilename(title: string): string {
	// Sanitize the title for use as a filename
	let sanitized = title
		.trim()
		// Remove .md extension if user included it
		.replace(/\.md$/i, '')
		// Remove or replace problematic characters
		.replace(/[<>:"/\\|?*]/g, '')
		// Replace multiple spaces with single space
		.replace(/\s+/g, ' ')
		// Limit length (leave room for .md extension and potential suffix)
		.slice(0, 200);

	// Handle empty or whitespace-only titles
	if (!sanitized) {
		sanitized = 'Untitled';
	}

	return `${sanitized}.md`;
}
