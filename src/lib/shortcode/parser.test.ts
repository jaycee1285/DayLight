import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { parseShortcodes } from './parser';

describe('shortcodes (2026-11-15 set)', () => {
	beforeEach(() => {
		vi.useFakeTimers();
		vi.setSystemTime(new Date('2026-11-15T12:00:00')); // a Sunday
	});
	afterEach(() => vi.useRealTimers());

	it('@3d / @2w schedule once, N out (no recurrence)', () => {
		expect(parseShortcodes('Call Jacks @3d')).toMatchObject({ title: 'Call Jacks', scheduled: '2026-11-18', recurrence: null });
		expect(parseShortcodes('Mow @2w').scheduled).toBe('2026-11-29');
	});

	it('@every3d / @every2w repeat', () => {
		expect(parseShortcodes('Water plants @every3d').recurrence).toMatchObject({ frequency: 'daily', interval: 3 });
		expect(parseShortcodes('Backup @every2w').recurrence).toMatchObject({ frequency: 'weekly', interval: 2 });
	});

	it('@fri is the next Friday; same weekday means next week', () => {
		expect(parseShortcodes('Pay rent @fri').scheduled).toBe('2026-11-20');
		expect(parseShortcodes('Laundry @sun').scheduled).toBe('2026-11-22');
		// @wMWF still means weekly recurrence, not a weekday date
		expect(parseShortcodes('Gym @wMWF').recurrence).toMatchObject({ weekDays: ['mon', 'wed', 'fri'] });
	});

	it('@by sets due, rolling to next year once the date has passed', () => {
		expect(parseShortcodes('Oil change Grainger @by11-17 #house')).toMatchObject({
			title: 'Oil change Grainger',
			due: '2026-11-17',
			tags: ['house']
		});
		expect(parseShortcodes('Taxes @by4-15').due).toBe('2027-04-15');
	});

	it('@f marks float and keeps a typed date', () => {
		expect(parseShortcodes('check prosemirror @f @by11-30')).toMatchObject({
			title: 'check prosemirror',
			float: true,
			due: '2026-11-30',
			scheduled: null
		});
	});
});
