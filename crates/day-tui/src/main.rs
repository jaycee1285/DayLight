//! day-tui: a terminal client for the DayLight vault. All domain work happens in
//! `daylight-core` behind `daylight-protocol`; this binary renders what comes back.
mod app;
mod context;
mod create;
mod dates;
mod engine;
mod field;
mod habits;
mod keys;
mod prompt;
mod suggest;
mod theme;
mod today;
mod ui;

#[cfg(test)]
mod tests;

use std::path::PathBuf;

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// `--vault <dir>`, else `DAYLIGHT_TASKS_DIR`, else `~/syncthing/DayLight/Tasks`.
fn resolve_vault(args: &[String]) -> Result<String, String> {
    if let Some(position) = args.iter().position(|arg| arg == "--vault") {
        return args
            .get(position + 1)
            .cloned()
            .ok_or_else(|| "--vault needs a directory".to_owned());
    }
    if let Some(dir) = std::env::var_os("DAYLIGHT_TASKS_DIR") {
        return Ok(dir.to_string_lossy().into_owned());
    }
    Ok(home()
        .join("syncthing/DayLight/Tasks")
        .to_string_lossy()
        .into_owned())
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "day-tui [--vault <dir>]\n\nvault: --vault, else $DAYLIGHT_TASKS_DIR, else ~/syncthing/DayLight/Tasks"
        );
        return Ok(());
    }
    theme::set_no_color(theme::no_color_from_env());
    let vault = resolve_vault(&args).map_err(anyhow::Error::msg)?;
    let cache_dir = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".cache"))
        .join("daylight-tui");
    let mut app = app::App::new(vault, cache_dir, engine::Clock::System);
    app.first_paint();
    let mut terminal = ratatui::init();
    let result = app.run(&mut terminal);
    ratatui::restore();
    Ok(result?)
}
