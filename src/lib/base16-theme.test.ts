import { describe, expect, it } from 'vitest';
import { BASE16_THEME, generateThemeCss, parseThemeYaml } from './base16-theme';

const BASE16 = `system: "base16"
name: "akari-night"
variant: "dark"
accent: "e08780"
palette:
  base00: "#25231f"
  base01: "#383631"
  base02: "#4c4843"
  base03: "#a38566"
  base04: "#8f8a82"
  base05: "#e6ded3"
  base06: "#bfb9af"
  base07: "#e7e0d5"
  base08: "#e08780"
  base09: "#d9a46c"
  base0A: "#e0c080"
  base0B: "#9fbf7f"
  base0C: "#7fbfbf"
  base0D: "#80a0e0"
  base0E: "#c090d0"
  base0F: "#b08060"
`;

const GOGH = `---
name:    'Arc Light'
accent: "00ff00"
variant: 'Light'

color_01: '#0D1117'
color_02: '#C32424'
color_03: '#2E8B57'
color_04: '#B8860B'
color_05: '#1E5AA8'
color_06: '#8B3A9C'
color_07: '#207C80'
color_08: '#C9D1D9'
background: '#F5F6F7'
foreground: '#2F343F'
`;

describe('base16 theme conversion', () => {
	it('parses a base16 palette with variant and accent', () => {
		const c = parseThemeYaml(BASE16);
		expect(c.background).toBe('#25231f');
		expect(c.foreground).toBe('#e6ded3');
		expect(c.color4).toBe('#80a0e0');
		expect(c.accent).toBe('#e08780');
		expect(c.variant).toBe('dark');
	});

	it('parses a Gogh color_NN file', () => {
		const c = parseThemeYaml(GOGH);
		expect(c.background).toBe('#F5F6F7');
		expect(c.color0).toBe('#0D1117');
		expect(c.color4).toBe('#1E5AA8');
		expect(c.variant).toBe('light');
	});

	it('generates a Skeleton block for the live theme, mode from variant', () => {
		const dark = generateThemeCss(BASE16_THEME, parseThemeYaml(BASE16));
		expect(dark.isDark).toBe(true);
		expect(dark.css).toContain('[data-theme="base16-live"]');
		expect(dark.css).toContain('--color-surface-950:  37  35  31;');
		expect(dark.primaryHex).toBe('#E08780');

		const light = generateThemeCss(BASE16_THEME, parseThemeYaml(GOGH));
		expect(light.isDark).toBe(false);
		expect(light.css).toContain('--body-background-color: rgb(var(--color-surface-50));');
	});

	it('rejects a base16 file missing core slots', () => {
		expect(() => parseThemeYaml('system: base16\npalette:\n  base00: "#000000"\n', 'bad.yaml')).toThrow(/missing/);
	});
});
