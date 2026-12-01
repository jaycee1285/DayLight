//! Read-only theme probe; no vault, preferences or synced files are modified.
use daylight_core::themes::{Palette, ThemeMode, contrast, decode_yaml};

fn show(palette: Palette) -> Result<(), String> {
    let theme = palette.resolve()?;
    println!("{} · {:?}", theme.name, palette.mode);
    println!(
        "  accent #{:06x} · on-accent contrast {:.2}:1",
        theme.accent & 0xffffff,
        contrast(theme.on_accent, theme.accent)
    );
    for (name, ink, on) in [
        ("success", theme.success, theme.on_success),
        ("warning", theme.warning, theme.on_warning),
        ("error", theme.error, theme.on_error),
    ] {
        println!(
            "  {name}: #{:06x} · body contrast {:.2}:1 · paired text {:.2}:1",
            ink & 0xffffff,
            contrast(ink, theme.background),
            contrast(on, ink)
        );
    }
    println!(
        "  ANSI red #{:06x} · bright red #{:06x}",
        palette.colors["color1"] & 0xffffff,
        palette.colors["color9"] & 0xffffff
    );
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => {
            for (label, raw) in [
                (
                    "Synthetic Base16",
                    include_str!("../tests/fixtures/themes/base16.yaml"),
                ),
                (
                    "Synthetic Gogh",
                    include_str!("../tests/fixtures/themes/gogh.yaml"),
                ),
            ] {
                show(decode_yaml(raw, label, None)?)?;
            }
        }
        [path] | [path, _] => {
            let mode = match args.get(1).map(String::as_str) {
                None => None,
                Some("light") => Some(ThemeMode::Light),
                Some("dark") => Some(ThemeMode::Dark),
                _ => return Err("Mode must be light or dark".into()),
            };
            show(decode_yaml(&std::fs::read_to_string(path)?, path, mode)?)?;
        }
        _ => return Err("Usage: themes [SCHEME.yaml [light|dark]]".into()),
    }
    println!("Read-only probe; no vault, preference or synced file changed.");
    Ok(())
}
