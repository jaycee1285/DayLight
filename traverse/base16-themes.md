---
id: base16-themes
kind: presentation-boundary
authority:
  - runtime-theme-from-yaml
mutates:
  - localStorage (daylight-theme, daylight-b16)
  - document (<style id="daylight-base16">, data-theme, data-mode)
observes:
  - filesystem (<data>/../themes/*.yaml|*.yml — i.e. ~/syncthing/themes)
persists_to:
  - localStorage only (per device / per webview)
depends_on:
  - settings-layout-controls
staleness_risks:
  - the CSS is cached at pick time; editing the YAML later does not update the app until the theme is re-picked
  - meta.json mirrors the preference string (b16:<file>); dayshade reads meta.json theme names and may not know b16 names
entrypoints:
  - src/lib/base16-theme.ts
  - src-tauri/src/theme.rs (list_theme_files)
  - src/routes/settings/+page.svelte (theme select, "Synced themes folder" group)
  - src/app.html (pre-paint branch)
---

# Base16 Themes (runtime)

Added 2026-11-15 (Claude session with John). Reason: Android is stuck in Material You,
and the hardcoded Skeleton theme list meant every palette change needed a rebuild. Now
any base16 or Gogh YAML in the synced themes folder — the same set base16changer uses —
is selectable in Settings on desktop and phone.

## Flow
1. Settings → `getDataPath()` → Rust `list_theme_files(dataPath)` reads `<data>/../themes`
   (`~/syncthing/themes`; phone: `/storage/emulated/0/syncthing/syncthing/themes`).
2. Picking `b16:<file>` runs `prepareBase16Theme`: `parseThemeYaml` → `generateThemeCss`
   (the same conversion `generate-skeleton-themes.ts` uses for the baked themes) →
   CSS for `[data-theme="base16-live"]`, cached in localStorage `daylight-b16`
   (`{pref, css, mode}`) and injected as `<style id="daylight-base16">`.
3. `resolveThemePreference('b16:<file>')` (src/lib/theme.ts) re-injects the cached CSS and
   returns `base16-live`; `isDarkTheme('base16-live')` reads the cached mode, so
   `applyThemeAttributes` keeps data-theme + data-mode paired.
4. `app.html` pre-paint: if the stored preference is `b16:` and the cache matches, inject
   the CSS and set `base16-live` + mode before first paint (no flash).

## Rules
- Mode comes from the file's `variant:` when present, otherwise background luminance.
- Primary = explicit `accent:` if present, else a distinctive cursor/selection color, else blue.
- A cache that doesn't match the stored preference falls back to the light default.
- The baked Skeleton themes (`src/themes/*.css`, `THEMES` in src/lib/theme.ts) still work.

## Verification
- `nix develop -c bunx vitest run src/lib/base16-theme.test.ts` — base16 + Gogh parsing,
  dark/light, CSS shape.
- All 174 YAML files in `~/syncthing/themes` convert with no NaN/undefined (2026-11-15).

## Follow synced theme (`b16:@active`)
Settings → "Follow synced theme (set in Fokus)". On launch (and on pick) DayLight reads
`<data>/../themes/active.json` via Rust `read_active_theme`, converts `colors` with the same
`generateThemeCss`, caches it as `b16:@active` (so app.html pre-paints it), and re-applies.
Fokus writes that file whenever a theme is picked there.

## Sibling: Fokus launcher
`~/repos/FokusLauncher` reads the same YAML files (Settings → "Theme from synced folder…")
with the same accent/variant rules. Its slot mapping is in
`~/repos/FokusLauncher/traverse/synced-themes.md`. ColorBlendr (fork at
`~/repos/dz/ColorBlendr`, see its `SYNCED-THEMES.md`) opens the same YAML files and applies
them to Android's Material You colors. Change the rules in all three places together.

## Not done
- `generate-skeleton-themes.ts` still carries its own copy of the conversion; it should
  import `src/lib/base16-theme.ts` instead (left alone to avoid touching the build tool).
