use daylight_core::themes::{
    ThemeMode, contrast, decode_active, decode_yaml, resolve_active, resolve_yaml,
};

const BASE16: &str = include_str!("fixtures/themes/base16.yaml");
const NUMERIC: &str = include_str!("fixtures/themes/flat-numeric.yaml");
const GOGH: &str = include_str!("fixtures/themes/gogh.yaml");
const ACTIVE: &str = include_str!("fixtures/themes/active-v1.json");

fn yaml(raw: &str) -> daylight_core::themes::Palette {
    decode_yaml(raw, "fallback.yaml", None).unwrap()
}

#[test]
fn base16_fixture_normalizes_keys_and_maps_the_terminal_palette() {
    let palette = yaml(BASE16);
    assert_eq!(palette.name, "Synthetic Paper");
    assert_eq!(palette.mode, ThemeMode::Light);
    let expected = [
        0x101010, 0xd03040, 0x50a060, 0xe0c040, 0x6080d0, 0xb070c0, 0x40a0b0, 0xeeeeee, 0x555555,
        0xd03040, 0x50a060, 0xe0c040, 0x6080d0, 0xb070c0, 0x40a0b0, 0xffffff,
    ];
    for (index, rgb) in expected.into_iter().enumerate() {
        assert_eq!(palette.colors[&format!("color{index}")], 0xff000000 | rgb);
    }
    assert_eq!(palette.colors["base0a"], 0xffe0c040);
    assert_eq!(palette.colors["background"], 0xff101010);
    assert_eq!(palette.colors["surface"], 0xff202020);
    assert_eq!(palette.colors["surfacevariant"], 0xff303030);
}

#[test]
fn flat_scheme_and_numeric_scalars_preserve_hex_spelling() {
    let palette = decode_yaml(NUMERIC, "unused", Some(ThemeMode::Dark)).unwrap();
    assert_eq!(palette.name, "Numeric Ink");
    assert_eq!(palette.mode, ThemeMode::Dark);
    assert_eq!(palette.colors["base00"], 0xff012345);
    assert_eq!(palette.colors["base05"], 0xff999999);
    assert_eq!(palette.colors["base0d"], 0xff1e2345);
    assert_eq!(palette.colors["base0e"], 0xff000000);
    assert_eq!(palette.resolve().unwrap().background, 0xff012345);
}

#[test]
fn missing_optional_base16_slots_still_resolve() {
    let palette = decode_yaml(NUMERIC, "numeric", Some(ThemeMode::Light)).unwrap();
    let theme = palette.resolve().unwrap();
    assert_eq!(theme.surface, theme.background);
    assert_eq!(theme.surface_variant, theme.surface);
    assert_eq!(theme.accent, 0xff1e2345);
}

#[test]
fn missing_required_base16_slots_fail() {
    for slot in [
        "base00", "base05", "base08", "base0A", "base0B", "base0C", "base0D", "base0E",
    ] {
        let raw = NUMERIC
            .lines()
            .filter(|line| !line.starts_with(slot))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            decode_yaml(&raw, "incomplete", Some(ThemeMode::Dark)).is_err(),
            "{slot}"
        );
    }
}

#[test]
fn absent_or_empty_yaml_names_use_the_supplied_label() {
    for raw in [
        BASE16.replace("name: Synthetic Paper\n", ""),
        BASE16.replace("name: Synthetic Paper", "name: ''"),
        NUMERIC.replace("scheme: Numeric Ink\n", ""),
        NUMERIC.replace("scheme: Numeric Ink", "scheme: ''"),
    ] {
        let palette = decode_yaml(&raw, "Selected theme", Some(ThemeMode::Dark)).unwrap();
        assert_eq!(palette.name, "Selected theme");
    }
}

#[test]
fn yaml_mode_is_explicit_and_overrides_the_caller_default() {
    let palette = decode_yaml(BASE16, "paper", Some(ThemeMode::Dark)).unwrap();
    assert_eq!(palette.mode, ThemeMode::Light);
    assert!(!palette.resolve().unwrap().dark); // Deliberately dark background, declared light.
    let mode_only = BASE16.replace("variant: light", "mode: dark");
    assert_eq!(yaml(&mode_only).mode, ThemeMode::Dark);
    let agreeing = BASE16.replace("variant: light", "variant: light\nmode: light");
    assert_eq!(yaml(&agreeing).mode, ThemeMode::Light);
}

#[test]
fn yaml_missing_or_blank_mode_requires_a_caller_choice() {
    for raw in [
        BASE16.replace("variant: light\n", ""),
        BASE16.replace("variant: light", "variant: ''"),
    ] {
        assert!(decode_yaml(&raw, "no mode", None).is_err());
        assert_eq!(
            decode_yaml(&raw, "chosen", Some(ThemeMode::Dark))
                .unwrap()
                .mode,
            ThemeMode::Dark
        );
    }
}

#[test]
fn yaml_conflicting_or_invalid_modes_fail_even_with_a_default() {
    for mode in [
        "variant: sepia",
        "mode: sepia",
        "variant: light\nmode: dark",
    ] {
        let raw = BASE16.replace("variant: light", mode);
        assert!(
            decode_yaml(&raw, "bad mode", Some(ThemeMode::Light)).is_err(),
            "{mode}"
        );
    }
}

#[test]
fn malformed_present_colors_are_rejected_including_optional_slots() {
    for scalar in [
        "'12345'",
        "'1234567'",
        "'0x123456'",
        "null",
        "'#12345g'",
        "#123456",
    ] {
        for (original, key) in [
            ("  base00: '101010'", "base00"),
            ("  base01: '#202020'", "base01"),
        ] {
            let raw = BASE16.replace(original, &format!("  {key}: {scalar}"));
            assert!(
                decode_yaml(&raw, "malformed", None).is_err(),
                "{key}: {scalar}"
            );
        }
    }
}

#[test]
fn mixed_case_duplicates_are_rejected_instead_of_silently_overwriting() {
    let raw = format!("{BASE16}  base0a: 'ffffff'\n");
    assert!(decode_yaml(&raw, "duplicate", None).is_err());
}

#[test]
fn explicit_accent_is_preserved_and_absent_accent_uses_the_blue_slot() {
    let explicit = resolve_yaml(BASE16, "paper", None).unwrap();
    assert_eq!(explicit.accent, 0xff252525); // Low contrast is not a reason to substitute an accent.
    assert!(contrast(explicit.on_accent, explicit.accent) >= 4.5);
    let no_accent = BASE16.replace("accent: '#252525'\n", "");
    assert_eq!(
        resolve_yaml(&no_accent, "paper", None).unwrap().accent,
        0xff6080d0
    );
    let no_gogh_accent = GOGH.replace("accent: '010101'\n", "");
    assert_eq!(
        resolve_yaml(&no_gogh_accent, "terminal", None)
            .unwrap()
            .accent,
        0xff0000ff
    );
}

#[test]
fn gogh_preserves_distinct_normal_and_bright_ansi_colors() {
    let palette = yaml(GOGH);
    assert_eq!(palette.colors["color0"], 0xff000000);
    assert_eq!(palette.colors["color4"], 0xff0000ff);
    assert_eq!(palette.colors["color8"], 0xff080808);
    assert_eq!(palette.colors["color9"], 0xffff8888);
    assert_eq!(palette.colors["color12"], 0xff8888ff);
    assert_eq!(palette.colors["color15"], 0xffeeeeee);
    assert_eq!(palette.colors["cursor"], 0xff00ff00);
    assert_eq!(palette.colors["accent"], 0xff010101);
}

#[test]
fn gogh_missing_bright_colors_fall_back_without_overwriting_the_foreground() {
    let raw = GOGH
        .lines()
        .filter(|line| {
            ![
                "color_09", "color_10", "color_11", "color_12", "color_13", "color_14", "color_15",
                "color_16",
            ]
            .iter()
            .any(|key| line.starts_with(key))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let palette = yaml(&raw);
    for index in 8..15 {
        assert_eq!(
            palette.colors[&format!("color{index}")],
            palette.colors[&format!("color{}", index - 8)]
        );
    }
    assert_eq!(palette.colors["color15"], palette.colors["foreground"]);
}

#[test]
fn gogh_requires_background_foreground_and_the_first_eight_colors() {
    for key in [
        "background",
        "foreground",
        "color_01",
        "color_02",
        "color_03",
        "color_04",
        "color_05",
        "color_06",
        "color_07",
        "color_08",
    ] {
        let raw = GOGH
            .lines()
            .filter(|line| !line.starts_with(key))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(decode_yaml(&raw, "incomplete", None).is_err(), "{key}");
    }
}

#[test]
fn gogh_derived_slots_match_lab_with_out_of_gamut_channels_clamped() {
    // Goldens use go-colorful BlendLab(...).Clamped().Hex(). In-gamut values match Fokus.
    // Clamping intentionally fixes the current Fokus/base16changer uint8 wrapping bug:
    // the red/yellow midpoint must remain orange rather than wrapping to blue.
    let palette = yaml(GOGH);
    for (key, rgb) in [
        ("base01", 0x1b1b1b),
        ("base02", 0x303030),
        ("base04", 0x5e5e5e),
        ("base06", 0xc6c6c6),
        ("base09", 0xffa100),
        ("base0f", 0x925e14),
    ] {
        assert_eq!(palette.colors[key], 0xff000000 | rgb, "{key}");
    }
}

#[test]
fn active_v1_preserves_the_existing_resolved_roles_and_root_mode_authority() {
    let palette = decode_active(ACTIVE).unwrap();
    assert_eq!(palette.mode, ThemeMode::Light); // colors.variant is deliberately dark.
    let theme = resolve_active(ACTIVE).unwrap();
    assert_eq!(theme.name, "Synthetic Active");
    assert!(!theme.dark);
    assert_eq!(theme.background, 0xff000000);
    assert_eq!(theme.foreground, 0xffffffff);
    assert_eq!(theme.surface, 0xff111111);
    assert_eq!(theme.surface_variant, 0xff222222);
    assert_eq!(theme.accent, 0xffffff00);
    assert_eq!(theme.on_accent, 0xff000000);
    assert_eq!(theme.muted, 0xff999999);
    assert_eq!(theme.error, 0xffff8888);
    assert_eq!(palette.resolve().unwrap(), theme);
}

#[test]
fn active_keeps_legacy_ansi_only_palettes_usable() {
    let raw = r##"{"version":1,"name":"Legacy","mode":"dark","colors":{"color0":"#111111","color7":"#ffffff","color4":"#9988ff","color1":"#ff8888"}}"##;
    let theme = resolve_active(raw).unwrap();
    assert!(theme.dark);
    assert_eq!(theme.background, 0xff111111);
    assert_eq!(theme.accent, 0xff9988ff);
    assert_eq!(theme.surface, theme.background);
    assert_eq!(theme.surface_variant, theme.surface);
}

#[test]
fn active_requires_v1_name_and_explicit_root_mode() {
    for raw in [
        ACTIVE.replace("\"version\": 1", "\"version\": 2"),
        ACTIVE.replace("\"name\": \"Synthetic Active\"", "\"name\": \"\""),
        ACTIVE.replace("\"name\": \"Synthetic Active\",", ""),
        ACTIVE.replace("\"mode\": \"light\",", ""),
        ACTIVE.replace("\"mode\": \"light\"", "\"mode\": \"auto\""),
    ] {
        assert!(decode_active(&raw).is_err());
        assert!(resolve_active(&raw).is_err());
    }
}

#[test]
fn active_rejects_bad_present_optional_colors() {
    for scalar in ["\"12345\"", "\"0x123456\"", "null", "123456"] {
        let raw = ACTIVE.replace(
            "\"surface\": \"#111111\"",
            &format!("\"surface\": {scalar}"),
        );
        assert!(decode_active(&raw).is_err(), "{scalar}");
    }
}

#[test]
fn additive_semantic_roles_keep_raw_green_and_orange_with_readable_paired_text() {
    let theme = resolve_yaml(BASE16, "paper", None).unwrap();
    assert_eq!(theme.success, 0xff50a060);
    assert_eq!(theme.warning, 0xffd07020);
    assert_ne!(theme.warning, 0xffe0c040); // Yellow remains a separate palette color.
    assert!(contrast(theme.on_success, theme.success) >= 4.5);
    assert!(contrast(theme.on_warning, theme.warning) >= 4.5);
    assert!(contrast(theme.error, theme.background) >= 4.5);
    assert!(contrast(theme.on_error, theme.error) >= 4.5);
}

#[test]
fn low_contrast_status_inks_retain_their_hues_and_the_original_palette() {
    let raw = BASE16
        .replace("'101010'", "'ffffff'")
        .replace("'eeeeee'", "'000000'")
        .replace("'50a060'", "'b7d59a'")
        .replace("'d07020'", "'f5bb81'");
    let palette = yaml(&raw);
    assert_eq!(palette.colors["base0b"], 0xffb7d59a);
    assert_eq!(palette.colors["base09"], 0xfff5bb81);
    let theme = palette.resolve().unwrap();
    let channels = |color: u32| [16, 8, 0].map(|shift| (color >> shift) & 255);
    let [red, green, blue] = channels(theme.success);
    assert!(green > red && green > blue);
    let [red, green, blue] = channels(theme.warning);
    assert!(red > green && green > blue);
    assert!(contrast(theme.success, theme.background) >= 4.5);
    assert!(contrast(theme.warning, theme.background) >= 4.5);
    assert!(contrast(theme.on_success, theme.success) >= 4.5);
    assert!(contrast(theme.on_warning, theme.warning) >= 4.5);
}

#[test]
fn multiple_yaml_documents_and_duplicate_keys_fail() {
    for raw in [
        format!("{BASE16}\n---\n{BASE16}"),
        BASE16.replace("name: Synthetic Paper", "name: First\nname: Second"),
        format!("{BASE16}  base00: 'ffffff'\n"),
    ] {
        assert!(decode_yaml(&raw, "ambiguous", None).is_err());
    }
    assert!(decode_active(&format!("{ACTIVE}\n---\n{ACTIVE}")).is_err());
    assert!(
        decode_active(&ACTIVE.replace("\"version\": 1", "\"version\": 1, \"version\": 1")).is_err()
    );
}

#[test]
fn yaml_aliases_retain_hex_scalar_spelling_in_nested_palettes() {
    let raw = BASE16
        .replace("  base00: '101010'", "  base00: &ink 012345")
        .replace("  base01: '#202020'", "  base01: *ink");
    let palette = yaml(&raw);
    assert_eq!(palette.colors["base00"], 0xff012345);
    assert_eq!(palette.colors["base01"], 0xff012345);
    let nested = "variant: dark\nname: Aliased palette\nshared: &colors\n  base00: 012345\n  base05: 999999\n  base08: 123456\n  base0a: 234567\n  base0b: 345678\n  base0c: 456789\n  base0d: 1e2345\n  base0e: 000000\nsystem: base16\npalette: *colors\n";
    assert_eq!(yaml(nested).colors["base0d"], 0xff1e2345);
}
