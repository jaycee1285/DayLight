/**
 * Base16 / terminal-palette → Skeleton theme conversion, usable at runtime.
 *
 * This is the conversion `generate-skeleton-themes.ts` used to bake themes into
 * src/themes/*.css at build time. It now lives here so DayLight can apply any
 * YAML theme from the synced themes folder (`~/syncthing/themes`, the same set
 * base16changer uses) without regenerating CSS or rebuilding the app.
 *
 * Accepted YAML shapes (both appear in ~/syncthing/themes):
 *   - base16:  `system: base16`, `palette: { base00..base0F }`, optional `variant`, `accent`
 *   - Gogh:    `color_01..color_16`, `background`, `foreground`, `cursor`, optional `variant`, `accent`
 *
 * Applying: the generated CSS targets `[data-theme="base16-live"]` and is injected
 * as one <style> element. The chosen file's CSS + mode are cached in localStorage
 * so app.html can paint the theme before the app (or the filesystem) is ready.
 */

export type RGB = [number, number, number];

/** Kitty-style color map: background, foreground, color0..color15, accent, cursor… */
export interface TermColors {
	background: string;
	foreground: string;
	variant?: 'light' | 'dark';
	[key: string]: string | undefined;
}

export const BASE16_THEME = 'base16-live';
export const BASE16_PREFIX = 'b16:';
const CACHE_KEY = 'daylight-b16';
const STYLE_ID = 'daylight-base16';

// ── color helpers ────────────────────────────────────────────────────

export function hexToRgb(hex: string): RGB {
	const h = hex.replace('#', '');
	return [parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)];
}

function lerp(a: RGB, b: RGB, t: number): RGB {
	return [
		Math.round(a[0] + (b[0] - a[0]) * t),
		Math.round(a[1] + (b[1] - a[1]) * t),
		Math.round(a[2] + (b[2] - a[2]) * t)
	];
}

export function luminance(rgb: RGB): number {
	const [r, g, b] = rgb.map((c) => {
		const s = c / 255;
		return s <= 0.04045 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
	});
	return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrastRatio(a: RGB, b: RGB): number {
	const la = luminance(a);
	const lb = luminance(b);
	return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

function padTriplet(rgb: RGB): string {
	return `${String(rgb[0]).padStart(3)} ${String(rgb[1]).padStart(3)} ${String(rgb[2]).padStart(3)}`;
}

function toHex(rgb: RGB): string {
	return `#${rgb.map((c) => c.toString(16).padStart(2, '0')).join('')}`.toUpperCase();
}

function pickOnColor(bg: RGB): RGB {
	const white: RGB = [255, 255, 255];
	const black: RGB = [0, 0, 0];
	return contrastRatio(white, bg) >= contrastRatio(black, bg) ? white : black;
}

function colorDistance(a: RGB, b: RGB): number {
	return Math.sqrt((a[0] - b[0]) ** 2 + (a[1] - b[1]) ** 2 + (a[2] - b[2]) ** 2);
}

function saturation(rgb: RGB): number {
	const max = Math.max(...rgb);
	const min = Math.min(...rgb);
	return max === 0 ? 0 : (max - min) / max;
}

function isDistinctiveAccent(color: RGB, bg: RGB, fg: RGB, minDistance = 60, minSaturation = 0.35): boolean {
	return (
		colorDistance(color, bg) > minDistance &&
		colorDistance(color, fg) > minDistance &&
		saturation(color) > minSaturation
	);
}

function getColor(colors: TermColors, key: string): RGB | null {
	const val = colors[key];
	if (!val || !/^#[0-9a-fA-F]{6}$/.test(val)) return null;
	return hexToRgb(val);
}

/** Cursor / selection / border / url colors, in priority order; null → caller uses blue. */
function findAccentColor(colors: TermColors, bg: RGB, fg: RGB): { color: RGB; source: string } | null {
	for (const key of ['accent', 'cursor', 'selection_background', 'active_border_color', 'url_color', 'color16', 'color17']) {
		const rgb = getColor(colors, key);
		if (rgb && isDistinctiveAccent(rgb, bg, fg)) return { color: rgb, source: key };
	}
	return null;
}

// ── scales ───────────────────────────────────────────────────────────

const STEPS = [50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 950];

function generateColorScale(base: RGB): Record<number, RGB> {
	const white: RGB = [255, 255, 255];
	const black: RGB = [0, 0, 0];
	const tints = [0.92, 0.8, 0.65, 0.45, 0.22]; // 50..400
	const shades = [0.18, 0.33, 0.45, 0.6, 0.72]; // 600..950
	const result: Record<number, RGB> = {};
	for (let i = 0; i < 5; i++) result[STEPS[i]] = lerp(base, white, tints[i]);
	result[500] = base;
	for (let i = 0; i < 5; i++) result[STEPS[i + 6]] = lerp(base, black, shades[i]);
	return result;
}

/** Dark: 50 = fg (lightest text) … 950 = bg (body). */
function darkSurfaceScale(bg: RGB, fg: RGB): Record<number, RGB> {
	const factors: Record<number, number> = {
		50: 0, 100: 0.05, 200: 0.45, 300: 0.65, 400: 0.72, 500: 0.78,
		600: 0.82, 700: 0.87, 800: 0.93, 900: 0.97, 950: 1.0
	};
	const result: Record<number, RGB> = {};
	for (const [step, t] of Object.entries(factors)) result[Number(step)] = lerp(fg, bg, t);
	return result;
}

/** Light: 50 = bg (body) … 950 = fg (ink). */
function lightSurfaceScale(bg: RGB, fg: RGB): Record<number, RGB> {
	const factors: Record<number, number> = {
		50: 0, 100: 0.04, 200: 0.08, 300: 0.14, 400: 0.25, 500: 0.4,
		600: 0.55, 700: 0.65, 800: 0.78, 900: 0.88, 950: 1.0
	};
	const result: Record<number, RGB> = {};
	for (const [step, t] of Object.entries(factors)) result[Number(step)] = lerp(bg, fg, t);
	return result;
}

// ── parsing ──────────────────────────────────────────────────────────

const HEX = /^#?([0-9a-fA-F]{6})$/;

function readVariant(text: string): 'light' | 'dark' | undefined {
	const v = text.match(/^variant:\s*["']?(\w+)["']?\s*$/im)?.[1]?.toLowerCase();
	return v === 'light' || v === 'dark' ? v : undefined;
}

/** Parse a base16 or Gogh YAML theme file's text. Throws on a base16 file missing core slots. */
export function parseThemeYaml(text: string, label = 'theme'): TermColors {
	const variant = readVariant(text);
	const accent = text.match(/^accent:\s*["']?#?([0-9a-fA-F]{6})["']?\s*$/m)?.[1];

	if (/^system:\s*["']?base16["']?\s*$/m.test(text)) {
		const palette = Object.fromEntries(
			[...text.matchAll(/^\s*(base[0-9a-fA-F]{2}):\s*["']?#?([0-9a-fA-F]{6})["']?/gm)].map(([, key, value]) => [
				key.toLowerCase(),
				`#${value}`
			])
		);
		for (const key of ['base00', 'base05', 'base08', 'base0a', 'base0b', 'base0c', 'base0d', 'base0e']) {
			if (!palette[key]) throw new Error(`${label}: missing ${key}`);
		}
		const result: TermColors = { background: palette.base00, foreground: palette.base05, variant };
		const ansi = ['base00', 'base08', 'base0b', 'base0a', 'base0d', 'base0e', 'base0c', 'base05',
			'base03', 'base08', 'base0b', 'base0a', 'base0d', 'base0e', 'base0c', 'base07'];
		ansi.forEach((key, index) => {
			if (palette[key]) result[`color${index}`] = palette[key];
		});
		if (accent) result.accent = `#${accent}`;
		return result;
	}

	// Gogh: color_01..color_16 → color0..color15, plus background/foreground/cursor.
	const result: TermColors = { background: '#000000', foreground: '#ffffff', variant };
	for (const line of text.split('\n')) {
		const match = line.match(/^\s*(\w+):\s*["']?(#[0-9a-fA-F]{6})["']?/);
		if (!match) continue;
		const [, key, value] = match;
		if (key === 'background' || key === 'foreground' || key === 'cursor') {
			result[key] = value;
		} else {
			const n = key.match(/^color_(\d+)$/);
			if (n) result[`color${parseInt(n[1], 10) - 1}`] = value;
		}
	}
	if (accent && HEX.test(accent)) result.accent = `#${accent}`;
	return result;
}

// ── CSS generation ───────────────────────────────────────────────────

export interface ThemeCssResult {
	css: string;
	isDark: boolean;
	primarySource: string;
	primaryHex: string;
}

/** Skeleton variable block for one theme. `variant` in the file wins over luminance. */
export function generateThemeCss(dataTheme: string, colors: TermColors): ThemeCssResult {
	const bg = hexToRgb(colors.background);
	const fg = hexToRgb(colors.foreground);
	const isDark = colors.variant ? colors.variant === 'dark' : luminance(bg) < 0.2;
	const surface = isDark ? darkSurfaceScale(bg, fg) : lightSurfaceScale(bg, fg);

	const explicitAccent = getColor(colors, 'accent');
	const detected = explicitAccent ? { color: explicitAccent, source: 'accent' } : findAccentColor(colors, bg, fg);
	const blue = getColor(colors, 'color4') ?? (isDark ? ([100, 149, 237] as RGB) : ([65, 105, 225] as RGB));
	const brightBlue = getColor(colors, 'color12');
	const primaryBase = detected ? detected.color : isDark && brightBlue ? brightBlue : blue;
	const primarySource = detected ? detected.source : 'color4 (blue)';

	const scales: [string, string, Record<number, RGB>][] = [
		['primary', `${primarySource}: ${toHex(primaryBase)}`, generateColorScale(primaryBase)],
		['secondary', 'magenta', generateColorScale(getColor(colors, 'color5') ?? [186, 85, 211])],
		['tertiary', 'green', generateColorScale(getColor(colors, 'color2') ?? [76, 175, 80])],
		// The accent role IS the theme's accent (explicit `accent:`, else base0D) — the base16changer
		// rule in ~/repos/base16changer/ACCENT-COLORS.md. It used to be cyan, which read as forced blue.
		['accent', `${primarySource}: ${toHex(primaryBase)}`, generateColorScale(primaryBase)]
	];

	const green = getColor(colors, 'color2') ?? ([76, 175, 80] as RGB);
	const red = getColor(colors, 'color1') ?? ([244, 67, 54] as RGB);
	const brightRed = getColor(colors, 'color9');
	const yellow = getColor(colors, 'color3') ?? ([255, 193, 7] as RGB);
	const brightYellow = getColor(colors, 'color11');
	const selBg = getColor(colors, 'selection_background') ?? surface[300];
	const selFg = getColor(colors, 'selection_foreground') ?? fg;

	let css = `[data-theme="${dataTheme}"] {\n  /* --- Surfaces --- */\n`;
	for (const s of STEPS) css += `  --color-surface-${s}: ${padTriplet(surface[s])}; /* ${toHex(surface[s])} */\n`;
	for (const [name, note, scale] of scales) {
		css += `\n  /* --- ${name[0].toUpperCase()}${name.slice(1)} (${note}) --- */\n`;
		for (const s of STEPS) css += `  --color-${name}-${s}: ${padTriplet(scale[s])};\n`;
	}
	css += `\n  /* --- Semantic --- */\n`;
	css += `  --color-success-500: ${padTriplet(green)};\n`;
	css += `  --color-warning-500: ${padTriplet(isDark && brightYellow ? brightYellow : yellow)};\n`;
	css += `  --color-error-500:   ${padTriplet(isDark && brightRed ? brightRed : red)};\n`;
	css += `\n  /* --- App defaults --- */\n`;
	css += `  --body-background-color: rgb(var(--color-surface-${isDark ? '950' : '50'}));\n`;
	css += `  --body-text-color:       ${padTriplet(fg)};\n\n`;
	css += `  --theme-selection-bg:    ${padTriplet(selBg)};\n`;
	css += `  --theme-selection-fg:    ${padTriplet(selFg)};\n\n`;
	css += `  --color-on-primary:      ${padTriplet(pickOnColor(primaryBase))};\n`;
	css += `  --color-overlay:         0 0 0;\n`;
	css += `  --color-shadow:          0 0 0;\n`;
	css += isDark
		? `  --color-hover-bg:        var(--color-surface-700);\n  --color-hover-bg-strong: var(--color-surface-600);\n`
		: `  --color-hover-bg:        var(--color-surface-200);\n  --color-hover-bg-strong: var(--color-surface-300);\n`;
	css += `}\n`;
	return { css, isDark, primarySource, primaryHex: toHex(primaryBase) };
}

// ── runtime: cache + apply ───────────────────────────────────────────

export interface Base16Cache {
	pref: string;
	css: string;
	mode: 'light' | 'dark';
}

export function isBase16Preference(pref: string | null | undefined): pref is string {
	return !!pref && pref.startsWith(BASE16_PREFIX);
}

export function readBase16Cache(): Base16Cache | null {
	try {
		const raw = localStorage.getItem(CACHE_KEY);
		return raw ? (JSON.parse(raw) as Base16Cache) : null;
	} catch {
		return null;
	}
}

/** Put the theme's CSS in the document (one shared <style>, replaced on change). */
export function injectBase16Css(css: string): void {
	if (typeof document === 'undefined') return;
	let el = document.getElementById(STYLE_ID) as HTMLStyleElement | null;
	if (!el) {
		el = document.createElement('style');
		el.id = STYLE_ID;
		document.head.appendChild(el);
	}
	if (el.textContent !== css) el.textContent = css;
}

/** Convert a theme file, cache it, inject it. Returns the cache entry (pref = `b16:<file>`). */
export function prepareBase16Theme(fileName: string, text: string): Base16Cache {
	const { css, isDark } = generateThemeCss(BASE16_THEME, parseThemeYaml(text, fileName));
	const entry: Base16Cache = { pref: `${BASE16_PREFIX}${fileName}`, css, mode: isDark ? 'dark' : 'light' };
	try {
		localStorage.setItem(CACHE_KEY, JSON.stringify(entry));
	} catch {
		// Storage unavailable: theme still applies for this session.
	}
	injectBase16Css(css);
	return entry;
}

/**
 * "Follow synced theme": the theme the Fokus launcher last published to
 * `<sync root>/themes/active.json` (`colors` is already in TermColors shape, hex with `#`).
 */
export const BASE16_ACTIVE = `${BASE16_PREFIX}@active`;

/**
 * Read active.json, convert it, cache + inject it. True only when the generated CSS differs from
 * what was cached (so callers re-apply attributes only on a real change). False if absent/unusable.
 */
export async function refreshActiveTheme(dataPath: string): Promise<boolean> {
	try {
		const { invoke } = await import('@tauri-apps/api/core');
		const text = await invoke<string | null>('read_active_theme', { dataPath });
		if (!text) return false;
		const active = JSON.parse(text) as { name?: string; colors?: Record<string, string> };
		const c = active.colors;
		if (!c?.background || !c?.foreground) return false;
		const colors: TermColors = {
			...c,
			background: c.background,
			foreground: c.foreground,
			variant: c.variant === 'light' || c.variant === 'dark' ? c.variant : undefined
		};
		const { css, isDark } = generateThemeCss(BASE16_THEME, colors);
		const previous = readBase16Cache();
		const changed = previous?.pref !== BASE16_ACTIVE || previous.css !== css;
		const entry: Base16Cache = { pref: BASE16_ACTIVE, css, mode: isDark ? 'dark' : 'light' };
		try {
			localStorage.setItem(CACHE_KEY, JSON.stringify(entry));
		} catch {
			// Storage unavailable: still applies this session.
		}
		injectBase16Css(css);
		return changed;
	} catch {
		return false;
	}
}

export interface ThemeFile {
	name: string;
	content: string;
}

/** List YAML themes from `<data path>/../themes` (i.e. ~/syncthing/themes). Tauri only. */
export async function listBase16Themes(dataPath: string): Promise<ThemeFile[]> {
	const { invoke } = await import('@tauri-apps/api/core');
	return invoke<ThemeFile[]>('list_theme_files', { dataPath });
}
