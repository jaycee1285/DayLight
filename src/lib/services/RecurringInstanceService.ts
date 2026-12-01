/**
 * RecurringInstanceService
 *
 * Manages recurring task instances for Obsidian Bases integration.
 * Responsible for:
 * - Populating active_instances when tasks become due
 * - Running on load and at midnight
 * - Tracking completion/skip history
 */

import { getTodayDate } from '$lib/domain/task';
import type { TaskFrontmatter } from '$lib/storage/frontmatter';

/**
 * Check if a recurring task should appear in "Now" group
 *
 * @param frontmatter The task frontmatter
 * @param today Optional override for today's date (for testing)
 * @returns true if task is active today
 */
export function isActiveToday(frontmatter: TaskFrontmatter, today: string = getTodayDate()): boolean {
	const rescheduledMap = frontmatter.rescheduled_instances;

	for (const date of frontmatter.active_instances) {
		if (frontmatter.complete_instances.includes(date)) continue;
		if (frontmatter.skipped_instances.includes(date)) continue;

		const effectiveDate = rescheduledMap[date] || date;
		if (effectiveDate === today) return true;
	}

	return false;
}

/**
 * Check if a recurring task has past uncompleted instances
 *
 * @param frontmatter The task frontmatter
 * @param today Optional override for today's date (for testing)
 * @returns true if there are past active instances not in complete/skipped
 */
export function hasPastUncompletedInstances(frontmatter: TaskFrontmatter, today: string = getTodayDate()): boolean {
	// If task has been rescheduled to the future, ignore past instances
	if (frontmatter.scheduled && frontmatter.scheduled > today) {
		return false;
	}

	const rescheduledMap = frontmatter.rescheduled_instances;

	for (const date of frontmatter.active_instances) {
		if (frontmatter.complete_instances.includes(date)) continue;
		if (frontmatter.skipped_instances.includes(date)) continue;

		const effectiveDate = rescheduledMap[date] || date;

		// Only count as past if effective date is before today
		if (effectiveDate >= today) continue;

		return true;
	}

	return false;
}

/**
 * Determine the task date group for Bases view
 *
 * Attention-based grouping:
 * - Now: Needs action today
 * - Past: Overdue, needs action
 * - Upcoming: Will need attention on a known future date
 * - Wrapped: Not demanding attention (quiet backlog)
 *
 * @param frontmatter The task frontmatter
 * @param today Optional override for today's date (for testing)
 * @returns Group name: 'Wrapped', 'Past', 'Now', or 'Upcoming'
 */
export function getTaskDateGroup(frontmatter: TaskFrontmatter, today: string = getTodayDate()): 'Wrapped' | 'Past' | 'Now' | 'Upcoming' {

	// 1. Status 'done' → Wrapped (permanently closed)
	if (frontmatter.status === 'done') {
		return 'Wrapped';
	}

	if (frontmatter.status === 'float') {
		return 'Upcoming';
	}

	// 2. Completed today → Wrapped
	//    Exception: non-recurring task re-scheduled for today (activity ledger: "do it again")
	if (frontmatter.complete_instances.includes(today)) {
		if (frontmatter.recurrence || frontmatter.scheduled !== today) {
			return 'Wrapped';
		}
	}

	// 3. Recurring task logic
	if (frontmatter.recurrence) {
		// Has past uncompleted instances → Past
		if (hasPastUncompletedInstances(frontmatter, today)) {
			return 'Past';
		}

		// Today is active and not completed/skipped → Now
		if (isActiveToday(frontmatter, today)) {
			return 'Now';
		}

		// Manually scheduled for today (overrides RRULE pattern) → Now
		if (frontmatter.scheduled === today) {
			return 'Now';
		}

		// Has recurrence but no active instances yet → Upcoming
		return 'Upcoming';
	}

	// 4. Non-recurring: Due or scheduled today → Now
	if (frontmatter.scheduled === today || frontmatter.due === today) {
		return 'Now';
	}

	// 5. Non-recurring: Past scheduled date
	if (frontmatter.scheduled && frontmatter.scheduled < today) {
		// Was completed on the scheduled date → Wrapped (done)
		if (frontmatter.complete_instances.includes(frontmatter.scheduled)) {
			return 'Wrapped';
		}
		// Not completed → Past (overdue)
		return 'Past';
	}

	// 6. Non-recurring: Past due date
	if (frontmatter.due && frontmatter.due < today) {
		// Was completed on the due date → Wrapped (done)
		if (frontmatter.complete_instances.includes(frontmatter.due)) {
			return 'Wrapped';
		}
		// Not completed → Past (overdue)
		return 'Past';
	}

	// 7. Non-recurring: Future scheduled or due date → Upcoming
	if ((frontmatter.scheduled && frontmatter.scheduled > today) ||
		(frontmatter.due && frontmatter.due > today)) {
		return 'Upcoming';
	}

	// 8. Everything else (no scheduled/due date, no recurrence) → Wrapped (quiet backlog)
	return 'Wrapped';
}

/**
 * Calculate urgency score for task sorting
 *
 * @param frontmatter The task frontmatter
 * @param today Optional override for today's date (for testing)
 * @returns Urgency score (higher = more urgent)
 */
export function calculateUrgencyScore(frontmatter: TaskFrontmatter, today: string = getTodayDate()): number {
	const priorityWeight = getPriorityWeight(frontmatter.priority);
	const daysUntilNext = getDaysUntilNext(frontmatter, today);

	if (daysUntilNext === null) {
		return priorityWeight;
	}

	// Add urgency based on proximity (closer = higher score)
	return priorityWeight + Math.max(0, 10 - daysUntilNext);
}

/**
 * Get priority weight for scoring
 */
function getPriorityWeight(priority: string): number {
	switch (priority) {
		case 'high': return 3;
		case 'normal': return 2;
		case 'low': return 1;
		case 'none': return 0;
		default: return 999; // Unknown priority sorts last
	}
}

/**
 * Get days until next occurrence (due or scheduled)
 */
function getDaysUntilNext(frontmatter: TaskFrontmatter, today: string = getTodayDate()): number | null {
	const todayMs = new Date(today).getTime();

	let nextDate: string | null = null;

	// Check scheduled date
	if (frontmatter.scheduled && frontmatter.scheduled >= today) {
		nextDate = frontmatter.scheduled;
	}

	// Check due date (prefer earlier)
	if (frontmatter.due && frontmatter.due >= today) {
		if (!nextDate || frontmatter.due < nextDate) {
			nextDate = frontmatter.due;
		}
	}

	if (!nextDate) {
		return null;
	}

	const nextMs = new Date(nextDate).getTime();
	return Math.floor((nextMs - todayMs) / (1000 * 60 * 60 * 24));
}
