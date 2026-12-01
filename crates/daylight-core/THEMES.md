# Shared theme contract

The crate decodes theme data and resolves platform-neutral ARGB roles. Clients own
file reads, folder grants, selection, caching and the application of those roles.
Decoding never writes `active.json`, chooses a new theme or touches a task vault.

`resolve_active(raw)` keeps the existing active.json v1 interface. Its top-level
`mode` is authoritative; `colors.variant` cannot override it. Legacy ANSI-only
publishers remain supported. The original ten resolved fields retain their
behavior for valid inputs. Present malformed colors, including optional surfaces,
now fail explicitly rather than silently falling back.

`decode_yaml(raw, label, fallback_mode)` accepts:

- Base16 `system: base16` with nested `palette`, and classic flat `scheme`/`baseXX`.
  The eight required slots follow DayLight: 00, 05, 08, 0A, 0B, 0C, 0D, 0E.
  Optional surfaces/comments/bright-white slots retain documented fallbacks.
- Gogh root background/foreground plus `color_01..color_08`; declared bright slots
  `color_09..color_16` remain distinct. Missing bright slots use their normal ANSI
  counterpart, with foreground for missing bright white.

`name`, then classic `scheme`, then the supplied label names an import. YAML's
explicit `mode` or `variant` wins the caller fallback. Conflicting declarations
or an invalid nonempty mode fail; missing/blank metadata requires an explicit
`ThemeMode::Light` or `Dark`. Background brightness never chooses mode.

`decode_active` and `decode_yaml` return an owned `Palette` with lowercase color
keys and ARGB values (`surfacevariant` is lowercase too). Original ANSI colors
are retained. `Palette::resolve()` produces the same `Theme` as the convenience
`resolve_yaml` / `resolve_active` calls. No subscription or GUI dependency is added.

An explicit accent remains exact, including low-contrast accents; its paired text
is resolved independently. Otherwise use Base16 base0D or Gogh color_05. Cursor,
saturation and automatic accent promotion do not choose a replacement accent.
Unknown metadata is ignored; duplicate normalized color keys are errors.

Six-digit RGB colors may have a quoted leading `#`, or omit it. YAML's plain
six-hex scalar spelling is preserved before automatic numeric conversion, so
`012345`, `000000`, and `1e2345` remain those RGB values. Short/long/invalid colors
and a bare `#abcdef` YAML comment are rejected. Aliases follow the YAML loader;
multiple documents and duplicate mappings fail. active.json color values remain
text, as its publisher contract requires.

Gogh Base16 surfaces use D65 CIELAB interpolation from background to foreground
at .1/.2/.4/.8. Red/yellow blend at .5 supplies orange; orange/background at .4
supplies brown. This follows the local reference's conversion shape while keeping
Gogh's original ANSI slots alongside derived Base16 slots.

`success` and `warning` are additive role inks from base0B and base09. Legacy
active palettes without those slots fall back to ANSI green/yellow, then readable
foreground. New status inks tint only as far toward black/white as needed for a
4.5:1 background contrast; the raw palette stays exact. On-success/on-warning/
on-error text also meets 4.5:1. Existing foreground/error/on-accent fallback
behavior is unchanged. These contrast checks do not certify a client render.

## Reference seam and intentional differences

- `src/lib/base16-theme.ts`: Base16 required slots, ANSI mapping and Gogh indexing.
- `~/repos/FokusLauncher/.../data/model/SyncedTheme.kt`: retained ANSI colors and
  D65 Lab math; theme selection remains outside this crate.
- `~/repos/base16changer/internal/scheme/gogh.go`: Lab interpolation factors.
- `~/.agents/skills/reverse-j-ui/SKILL.md`: explicit mode/accent and green/orange/red
  semantics. This overrides older web brightness/cursor inference.

The current Fokus/base16changer conversion casts out-of-gamut Lab channels to a
byte without clamping. The synthetic red `ff0000` / yellow `ffff00` midpoint wraps
to `08a1f7` (blue). The crate deliberately clamps to `ffa100` (orange), matching
`go-colorful BlendLab(...).Clamped().Hex()`. Its brown derivative is `925e14`.
Declared palette and ANSI colors never pass through this correction. Neighboring
reference code is unchanged; this compatibility difference is recorded for a
future coordinated fix rather than silently propagated into another client.

## JNI and delivery boundary

Protocol 1's stateless `theme` operation keeps default/`format: active` requests.
`format: yaml` additionally accepts `label` and an optional `mode: light|dark`.
All responses now include success/warning and their paired text roles as additive
fields. Invalid format/mode/color input remains a structured theme error. No vault
handle is needed.

The accepted DayMob 0.2 APK contains its recorded `af5bc1...` native source.
The subsequent 0.3 capture/habit-settings candidate packages the new theme backend
alongside its UI additions. Import controls and consuming the additive status
roles remain future client work; no import picker was added. Neither crate tests
nor packaging establish a phone smoke receipt for new theme behavior.

## Read-only probe

```sh
nix develop path:/home/john/repos/ferritor -c cargo run --manifest-path /home/john/repos/DayLight/crates/daylight-core/Cargo.toml --offline --locked --example themes
```

No arguments uses synthetic Base16/Gogh fixtures. Add `-- SCHEME.yaml light` (or
`dark`) to inspect a file; the explicit mode only fills absent YAML metadata.
The probe reports resolved roles, contrasts and normal/bright red without writing
preferences, synced files or a vault.
