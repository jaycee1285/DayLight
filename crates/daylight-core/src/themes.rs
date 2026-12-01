//! Shared active.json, Base16 and Gogh decoding. Clients retain I/O, selection and rendering.
use crate::document::Value;
use std::collections::BTreeMap;
use yaml_rust2::YamlLoader;
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::{Marker, TScalarStyle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
}
impl ThemeMode {
    fn parse(text: &str) -> Result<Self, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "light" => Ok(Self::Light),
            "dark" => Ok(Self::Dark),
            _ => Err("Theme mode must be light or dark".into()),
        }
    }
}

/// Normalized ARGB colors retain the original ANSI bright slots as well as Base16 roles.
/// A decoded palette is data, not a theme-selection preference or a synced-file writer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    pub name: String,
    pub mode: ThemeMode,
    pub colors: BTreeMap<String, u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    pub name: String,
    pub dark: bool,
    pub background: u32,
    pub foreground: u32,
    pub surface: u32,
    pub surface_variant: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub muted: u32,
    pub error: u32,
    pub success: u32,
    pub warning: u32,
    pub on_success: u32,
    pub on_warning: u32,
    pub on_error: u32,
}

impl Palette {
    pub fn resolve(&self) -> Result<Theme, String> {
        let color = |keys: &[&str]| keys.iter().find_map(|key| self.colors.get(*key)).copied();
        let required =
            |keys: &[&str]| color(keys).ok_or_else(|| format!("Missing theme color {}", keys[0]));
        let background = required(&["background", "base00", "color0"])?;
        let foreground = readable(required(&["foreground", "base05", "color7"])?, background);
        let surface = color(&["surface", "base01"]).unwrap_or(background);
        let surface_variant = color(&["surfacevariant", "base02"]).unwrap_or(surface);
        // Explicit accents are never promoted, inferred from cursor, or contrast-adjusted.
        let accent = required(&["accent", "base0d", "color4"])?;
        let error = readable(required(&["base08", "color1"])?, background);
        let success = readable_tint(
            color(&["base0b", "color2"]).unwrap_or(foreground),
            background,
        );
        // Orange, rather than yellow, keeps warnings distinct from a yellow accent.
        // Legacy active publishers without Base16 slots retain their ANSI yellow fallback.
        let warning = readable_tint(
            color(&["base09", "base0a", "color3"]).unwrap_or(foreground),
            background,
        );
        Ok(Theme {
            name: self.name.clone(),
            dark: self.mode == ThemeMode::Dark,
            background,
            foreground,
            surface,
            surface_variant,
            accent,
            on_accent: readable(foreground, accent),
            muted: readable(
                color(&["base04", "color8"]).unwrap_or(foreground),
                background,
            ),
            error,
            success,
            warning,
            on_success: readable(background, success),
            on_warning: readable(background, warning),
            on_error: readable(background, error),
        })
    }
}

pub fn resolve_active(raw: &str) -> Result<Theme, String> {
    decode_active(raw)?.resolve()
}

/// active.json's top-level mode is authoritative, including for legacy ANSI-only publishers.
pub fn decode_active(raw: &str) -> Result<Palette, String> {
    let root = root(raw, false)?;
    if root["version"].as_i64() != Some(1) {
        return Err("Unsupported active theme version".into());
    }
    let name = nonempty_text(&root, "name")?.ok_or("Theme name missing")?;
    let mode = ThemeMode::parse(
        root["mode"]
            .as_str()
            .ok_or("Theme mode must be light or dark")?,
    )?;
    let colors = colors(&root["colors"], false)?;
    let palette = Palette {
        name: name.into(),
        mode,
        colors,
    };
    palette.resolve()?;
    Ok(palette)
}

/// Resolve a YAML scheme without guessing light/dark from its brightness.
/// A missing/empty variant needs an explicit caller mode; a declared mode wins it.
pub fn resolve_yaml(
    raw: &str,
    label: &str,
    fallback_mode: Option<ThemeMode>,
) -> Result<Theme, String> {
    decode_yaml(raw, label, fallback_mode)?.resolve()
}

pub fn decode_yaml(
    raw: &str,
    label: &str,
    fallback_mode: Option<ThemeMode>,
) -> Result<Palette, String> {
    let root = root(raw, true)?;
    let mode = nonempty_text(&root, "mode")?
        .map(ThemeMode::parse)
        .transpose()?;
    let variant = nonempty_text(&root, "variant")?
        .map(ThemeMode::parse)
        .transpose()?;
    if mode.is_some() && variant.is_some() && mode != variant {
        return Err("Conflicting theme mode and variant".into());
    }
    let mode = mode
        .or(variant)
        .or(fallback_mode)
        .ok_or("Theme mode missing; supply light or dark explicitly")?;
    let name = nonempty_text(&root, "name")?
        .or(nonempty_text(&root, "scheme")?)
        .unwrap_or(label.trim());
    if name.is_empty() {
        return Err("Theme name/label missing".into());
    }
    let system = nonempty_text(&root, "system")?;
    if system.is_some_and(|value| !value.eq_ignore_ascii_case("base16")) {
        return Err("Unsupported theme system (expected base16 or Gogh colors)".into());
    }
    let base16 =
        system.is_some() || !root["palette"].is_badvalue() || !root["base00"].is_badvalue();
    let mut colors = if base16 {
        let source = if root["palette"].is_badvalue() {
            &root
        } else {
            &root["palette"]
        };
        let mut map = colors(source, false)?;
        for key in [
            "base00", "base05", "base08", "base0a", "base0b", "base0c", "base0d", "base0e",
        ] {
            need(&map, key)?;
        }
        map.insert("background".into(), need(&map, "base00")?);
        map.insert("foreground".into(), need(&map, "base05")?);
        for (index, slot) in [
            "base00", "base08", "base0b", "base0a", "base0d", "base0e", "base0c", "base05",
            "base03", "base08", "base0b", "base0a", "base0d", "base0e", "base0c", "base07",
        ]
        .iter()
        .enumerate()
        {
            let fallback = if index == 8 {
                need(&map, "base00")?
            } else {
                need(&map, "base05")?
            };
            map.insert(
                format!("color{index}"),
                map.get(*slot).copied().unwrap_or(fallback),
            );
        }
        map
    } else {
        let mut map = colors(&root, true)?;
        let bg = need(&map, "background")?;
        let fg = need(&map, "foreground")?;
        for index in 0..8 {
            need(&map, &format!("color{index}"))?;
        }
        for index in 8..16 {
            let fallback = if index == 15 {
                fg
            } else {
                need(&map, &format!("color{}", index - 8))?
            };
            map.entry(format!("color{index}")).or_insert(fallback);
        }
        map.insert("base00".into(), bg);
        map.insert("base05".into(), fg);
        for (slot, factor) in [
            ("base01", 0.1),
            ("base02", 0.2),
            ("base04", 0.4),
            ("base06", 0.8),
        ] {
            map.insert(slot.into(), blend_lab(bg, fg, factor));
        }
        for (slot, ansi) in [
            ("base03", 8),
            ("base07", 15),
            ("base08", 1),
            ("base0a", 3),
            ("base0b", 2),
            ("base0c", 6),
            ("base0d", 4),
            ("base0e", 5),
        ] {
            map.insert(slot.into(), need(&map, &format!("color{ansi}"))?);
        }
        let orange = blend_lab(need(&map, "base08")?, need(&map, "base0a")?, 0.5);
        map.insert("base09".into(), orange);
        map.insert("base0f".into(), blend_lab(orange, bg, 0.4));
        map
    };
    if base16 {
        // Root accent overrides a palette accent, as it does in the current scheme files.
        if let Some(value) = color_value(&root, "accent")? {
            colors.insert("accent".into(), value);
        }
    }
    let bg = need(&colors, "background")?;
    let surface = colors.get("base01").copied().unwrap_or(bg);
    colors.entry("surface".into()).or_insert(surface);
    let variant = colors.get("base02").copied().unwrap_or(surface);
    colors.entry("surfacevariant".into()).or_insert(variant);
    if !colors.contains_key("accent") {
        colors.insert("accent".into(), need(&colors, "base0d")?);
    }
    let palette = Palette {
        name: name.into(),
        mode,
        colors,
    };
    palette.resolve()?;
    Ok(palette)
}

fn need(colors: &BTreeMap<String, u32>, key: &str) -> Result<u32, String> {
    colors
        .get(key)
        .copied()
        .ok_or_else(|| format!("Missing theme color {key}"))
}
fn nonempty_text<'a>(root: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match &root[key] {
        Value::BadValue | Value::Null => Ok(None),
        Value::String(text) => Ok((!text.trim().is_empty()).then_some(text.trim())),
        _ => Err(format!("Theme {key} must be text")),
    }
}
fn parse_color(text: &str, key: &str) -> Result<u32, String> {
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!(
            "Invalid theme color {key}: expected six hex digits"
        ));
    }
    u32::from_str_radix(digits, 16)
        .map(|rgb| 0xff000000 | rgb)
        .map_err(|_| format!("Invalid theme color {key}"))
}
fn color_value(root: &Value, key: &str) -> Result<Option<u32>, String> {
    match &root[key] {
        Value::BadValue => Ok(None),
        Value::String(text) => parse_color(text, key).map(Some),
        _ => Err(format!(
            "Invalid theme color {key}: expected hex text (quote a leading #)"
        )),
    }
}
fn colors(value: &Value, gogh: bool) -> Result<BTreeMap<String, u32>, String> {
    let mapping = value
        .as_hash()
        .ok_or("Theme colors/palette must be one mapping")?;
    let mut output = BTreeMap::new();
    for (key, value) in mapping {
        let key = key
            .as_str()
            .ok_or("Theme color keys must be text")?
            .to_ascii_lowercase();
        let normalized = if gogh && key.starts_with("color_") {
            let index = key[6..]
                .parse::<usize>()
                .map_err(|_| format!("Invalid Gogh slot {key}"))?;
            if !(1..=16).contains(&index) {
                return Err(format!("Invalid Gogh slot {key}"));
            }
            format!("color{}", index - 1)
        } else {
            key.clone()
        };
        let known = matches!(
            normalized.as_str(),
            "background" | "foreground" | "surface" | "surfacevariant" | "accent" | "cursor"
        ) || (0..16).any(|index| {
            normalized == format!("base{index:02x}") || normalized == format!("color{index}")
        });
        if known {
            let color = parse_color(
                value.as_str().ok_or_else(|| {
                    format!("Invalid theme color {key}: expected hex text (quote a leading #)")
                })?,
                &key,
            )?;
            if output.insert(normalized.clone(), color).is_some() {
                return Err(format!("Duplicate theme color {normalized}"));
            }
        }
    }
    Ok(output)
}

/// YamlLoader normally resolves plain numbers before the application sees them.
/// Quote only exact six-hex scalar tokens in the event stream: 012345/000000/1e2345
/// retain their spelling, while malformed short/long numbers remain invalid colors.
#[derive(Default)]
struct HexLoader {
    loader: YamlLoader,
    documents: usize,
}
impl MarkedEventReceiver for HexLoader {
    fn on_event(&mut self, event: Event, mark: Marker) {
        let event = match event {
            Event::DocumentStart => {
                self.documents += 1;
                Event::DocumentStart
            }
            Event::Scalar(text, TScalarStyle::Plain, anchor, None)
                if text.len() == 6 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
            {
                Event::Scalar(text, TScalarStyle::DoubleQuoted, anchor, None)
            }
            event => event,
        };
        self.loader.on_event(event, mark);
    }
}
fn root(raw: &str, preserve_hex: bool) -> Result<Value, String> {
    let roots = if preserve_hex {
        let mut receiver = HexLoader::default();
        Parser::new(raw.chars())
            .load(&mut receiver, true)
            .map_err(|error| error.to_string())?;
        if receiver.documents != 1 {
            return Err("Expected one theme mapping".into());
        }
        // Loader rejects duplicate keys; after a loader error no valid root is published.
        receiver.loader.documents().to_vec()
    } else {
        YamlLoader::load_from_str(raw).map_err(|error| error.to_string())?
    };
    if roots.len() != 1 || roots[0].as_hash().is_none() {
        return Err("Expected one valid theme mapping (no duplicate keys)".into());
    }
    Ok(roots.into_iter().next().expect("one root checked"))
}

fn luminance(color: u32) -> f64 {
    [16, 8, 0]
        .into_iter()
        .zip([0.2126, 0.7152, 0.0722])
        .map(|(shift, weight)| {
            let value = f64::from((color >> shift) & 255) / 255.0;
            weight * linear(value)
        })
        .sum()
}
fn linear(value: f64) -> f64 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}
pub fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
fn readable(wanted: u32, background: u32) -> u32 {
    if contrast(wanted, background) >= 4.5 {
        wanted
    } else if contrast(0xff000000, background) > contrast(0xffffffff, background) {
        0xff000000
    } else {
        0xffffffff
    }
}

// New status inks move only as far toward black/white as readability needs;
// unlike the legacy text fallback this retains a green/orange status hue.
fn readable_tint(wanted: u32, background: u32) -> u32 {
    if contrast(wanted, background) >= 4.5 {
        return wanted;
    }
    let end = readable(wanted, background);
    let blend = |amount: f64| {
        [16, 8, 0].into_iter().fold(0xff000000, |rgb, shift| {
            let a = f64::from((wanted >> shift) & 255);
            let b = f64::from((end >> shift) & 255);
            rgb | (((a + (b - a) * amount).round() as u32) << shift)
        })
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if contrast(blend(middle), background) >= 4.5 {
            high = middle;
        } else {
            low = middle;
        }
    }
    blend(high)
}

// Same D65 CIELAB interpolation as base16changer's Gogh.ToBase16 and Fokus's
// SyncedThemeLoader.blendLab, with gamut clamping before byte conversion. Their
// uint8 wrap can turn the red/yellow midpoint blue. Declared ANSI colors stay exact.
fn blend_lab(first: u32, second: u32, factor: f64) -> u32 {
    fn f(value: f64) -> f64 {
        if value > 6.0_f64.powi(3) / 29.0_f64.powi(3) {
            value.cbrt()
        } else {
            value / (3.0 * (6.0_f64 / 29.0).powi(2)) + 4.0 / 29.0
        }
    }
    fn inverse(value: f64) -> f64 {
        if value > 6.0 / 29.0 {
            value.powi(3)
        } else {
            3.0 * (6.0_f64 / 29.0).powi(2) * (value - 4.0 / 29.0)
        }
    }
    fn lab(color: u32) -> [f64; 3] {
        let [r, g, b] = [16, 8, 0].map(|shift| linear(f64::from((color >> shift) & 255) / 255.0));
        let x = 0.4123907992659595 * r + 0.357584339383878 * g + 0.1804807884018343 * b;
        let y = 0.2126390058715104 * r + 0.7151686787677559 * g + 0.07219231536073372 * b;
        let z = 0.01933081871559185 * r + 0.119194779794626 * g + 0.9505321522496606 * b;
        let fy = f(y);
        [
            1.16 * fy - 0.16,
            5.0 * (f(x / 0.95047) - fy),
            2.0 * (fy - f(z / 1.08883)),
        ]
    }
    let a = lab(first);
    let b = lab(second);
    let c = [0, 1, 2].map(|i| a[i] + factor * (b[i] - a[i]));
    let l = (c[0] + 0.16) / 1.16;
    let x = 0.95047 * inverse(l + c[1] / 5.0);
    let y = inverse(l);
    let z = 1.08883 * inverse(l - c[2] / 2.0);
    let values = [
        3.2409699419045214 * x - 1.5373831775700935 * y - 0.4986107602930033 * z,
        -0.9692436362808798 * x + 1.8759675015077207 * y + 0.04155505740717561 * z,
        0.05563007969699361 * x - 0.2039769588889766 * y + 1.0569715142428786 * z,
    ];
    let rgb = values.map(|value| {
        let s = if value <= 0.0031308 {
            12.92 * value
        } else {
            1.055 * value.powf(1.0 / 2.4) - 0.055
        };
        (s.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    });
    0xff000000 | (u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_mode_and_accent_win_and_text_remains_readable() {
        let theme=resolve_active(r##"{"version":1,"name":"test","mode":"light","colors":{"background":"#111111","foreground":"#222222","surface":"#111111","accent":"#ffff00","base0d":"#00ffff","base08":"#330000"}}"##).unwrap();
        assert!(!theme.dark);
        assert_eq!(theme.accent, 0xffffff00);
        assert!(contrast(theme.foreground, theme.background) >= 4.5);
        assert!(contrast(theme.on_accent, theme.accent) >= 4.5);
        assert!(contrast(theme.error, theme.background) >= 4.5);
    }
    #[test]
    fn old_active_palette_can_fall_back_to_ansi_accent() {
        let theme=resolve_active(r##"{"version":1,"name":"old","mode":"dark","colors":{"background":"#111111","foreground":"#ffffff","color4":"#9988ff","color1":"#ff8888"}}"##).unwrap();
        assert_eq!(theme.accent, 0xff9988ff);
        assert_eq!(theme.surface, theme.background);
    }
    #[test]
    fn malformed_or_missing_mode_is_not_inferred_from_brightness() {
        assert!(resolve_active(r#"{"version":1,"name":"bad","colors":{}}"#).is_err());
        assert!(resolve_active(r#"{"version":9}"#).is_err());
    }
}
