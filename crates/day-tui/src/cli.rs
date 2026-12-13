//! Headless flags use the same protocol as the terminal UI. No terminal setup,
//! recurrence maintenance, cache publication, or client-side file writes.
use crate::engine::Clock;
use chrono::NaiveDate;
use daylight_core::{engine::Engine, storage::filesystem::FilesystemStorage};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

const HELP: &str = r#"day-tui [--vault DIR]                     Interactive task UI
 day-tui [--vault DIR] --float-panel        Interactive UI with Floats open
 day-tui [--vault DIR] HEADLESS FLAGS       JSON on stdout; errors on stderr

Read (never materializes recurrence or edits task files):
  --list [--day YYYY-MM-DD] [--float]      Grouped day snapshot, optionally floats only
  --day YYYY-MM-DD                       Same as --list --day DATE
  --float                                List float tasks
  --document ID                          Read one task, including body and raw Markdown

Write (exactly one action per invocation):
  --add TITLE                            Create or reuse a one-off task
  --edit ID                              Change only the supplied fields
  --move ID --to YYYY-MM-DD               Move to any day, including past days; reopen a float
  --move ID --float                       Return the task to Float
  --log-time ID --minutes N [--note TEXT]  Append whole minutes on --day (default today)
  --complete ID [--day YYYY-MM-DD]         Complete that date/recurring instance
  --incomplete ID [--day YYYY-MM-DD]       Reopen that date/recurring instance

Add/edit fields:
  --scheduled YYYY-MM-DD                  Work day (add defaults to --day/today)
  --due YYYY-MM-DD                        Deadline
  --float | --open                        Floating or open scheduling status
  --parent ID                            Parent document; its children start collapsed
  --body TEXT                            Markdown body; quote multiline text normally
  --priority none|low|normal|high
  --tag TEXT --project TEXT --context TEXT  Repeat each flag for multiple labels
  --labels 'tag +project @context'        Additional capture labels
  --title TITLE                          Rename with --edit (children follow the new name)
  --recurrence RRULE                      Optional recurrence with --add

Edit clearing: --scheduled none, --due none, --parent none detach/clear.
Label flags replace only their supplied lists on --edit; creation merges labels.
Move one recurring occurrence: --move ID --instance YYYY-MM-DD --to YYYY-MM-DD.
--float retains old dates; --move --to assigns a day and uses open status.
--edit --scheduled changes only that date; add --open to reopen a float. Completion is independent
for parent and child. IDs are returned by --list/--add, usually 'Task name.md'.

Advanced:
  --request JSON                         One daylight-protocol request (op required)
  --json                                 Explicit machine output (already the default)
  --vault DIR                            Else $DAYLIGHT_TASKS_DIR, else ~/syncthing/DayLight/Tasks
  --help, -h                             Show this help without opening the vault

Examples:
  day-tui --list --day 2026-12-10
  day-tui --add 'Codex task' --scheduled 2026-12-10
  day-tui --add 'codex subtask a' --parent 'Codex task.md' --float
  day-tui --log-time 'codex subtask a.md' --minutes 25 --day 2026-12-09
  day-tui --edit 'codex subtask a.md' --body 'Next step' --priority high
  day-tui --move 'codex subtask a.md' --to 2026-12-08
  day-tui --move 'codex subtask a.md' --float
"#;

const ACTIONS: &[&str] = &[
    "--add",
    "--edit",
    "--move",
    "--log-time",
    "--complete",
    "--incomplete",
    "--document",
    "--request",
];
const VALUES: &[&str] = &[
    "--vault",
    "--day",
    "--add",
    "--edit",
    "--move",
    "--log-time",
    "--complete",
    "--incomplete",
    "--document",
    "--request",
    "--scheduled",
    "--due",
    "--parent",
    "--body",
    "--priority",
    "--tag",
    "--project",
    "--context",
    "--labels",
    "--title",
    "--recurrence",
    "--to",
    "--instance",
    "--minutes",
    "--note",
];
const SWITCHES: &[&str] = &["--float", "--open", "--list", "--json"];

#[derive(Default)]
struct Options(BTreeMap<String, Vec<String>>);
impl Options {
    fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }
    fn get(&self, key: &str) -> Option<&str> {
        self.0
            .get(key)
            .and_then(|values| values.first())
            .map(String::as_str)
    }
    fn list(&self, key: &str) -> Option<Vec<String>> {
        self.0.get(key).cloned()
    }
    fn action(&self) -> Option<&str> {
        ACTIONS.iter().copied().find(|key| self.has(key))
    }
}

/// `None` preserves the ordinary interactive launch, including --vault alone.
/// Every headless invocation prints one complete protocol envelope on stdout.
pub fn run(args: &[String]) -> Option<Result<(), String>> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{HELP}");
        return Some(Ok(()));
    }
    let mut index = 0;
    let mut headless = false;
    while index < args.len() {
        match args[index].as_str() {
            "--vault" => index += 2,
            "--float-panel" => index += 1,
            _ => {
                headless = true;
                break;
            }
        }
    }
    if !headless {
        return None;
    }
    Some(execute(args, &Clock::System).and_then(|output| {
        serde_json::to_string(&output)
            .map(|text| println!("{text}"))
            .map_err(|error| error.to_string())
    }))
}

fn parse(args: &[String], clock: &Clock) -> Result<Options, String> {
    let mut options = Options::default();
    let mut index = 0;
    while index < args.len() {
        let (key, inline) = match args[index].split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => (args[index].as_str(), None),
        };
        let value = if VALUES.contains(&key) {
            if let Some(value) = inline {
                value.to_owned()
            } else {
                index += 1;
                let value = args
                    .get(index)
                    .ok_or_else(|| format!("{key} needs a value"))?;
                if value.starts_with("--") {
                    return Err(format!(
                        "{key} needs a value (use {key}=TEXT for text beginning with --)"
                    ));
                }
                value.clone()
            }
        } else if SWITCHES.contains(&key) && inline.is_none() {
            String::new()
        } else {
            return Err(format!("Unknown flag {key}; use --help"));
        };
        let repeated = ["--tag", "--project", "--context"].contains(&key);
        if options.has(key) && !repeated {
            return Err(format!("{key} may only be given once"));
        }
        options.0.entry(key.to_owned()).or_default().push(value);
        index += 1;
    }
    let actions = ACTIONS.iter().filter(|key| options.has(key)).count();
    if actions > 1 {
        return Err("Choose one action: --add, --edit, --move, --log-time, --complete, --incomplete, --document, or --request".into());
    }
    if options.has("--list") && actions != 0 {
        return Err("--list cannot be combined with a write or document/request action".into());
    }
    if options.has("--float") && options.has("--open") {
        return Err("Choose --float or --open".into());
    }
    let action = options.action().unwrap_or("--list");
    let allowed: &[&str] = match action {
        "--add" => &[
            "--scheduled",
            "--due",
            "--float",
            "--open",
            "--parent",
            "--body",
            "--priority",
            "--tag",
            "--project",
            "--context",
            "--labels",
            "--recurrence",
        ],
        "--edit" => &[
            "--scheduled",
            "--due",
            "--float",
            "--open",
            "--parent",
            "--body",
            "--priority",
            "--tag",
            "--project",
            "--context",
            "--labels",
            "--title",
        ],
        "--move" => &["--to", "--instance", "--float"],
        "--log-time" => &["--minutes", "--note"],
        "--list" => &["--list", "--float"],
        _ => &[],
    };
    for key in options.0.keys() {
        if ["--vault", "--day", "--json", action].contains(&key.as_str())
            || allowed.contains(&key.as_str())
        {
            continue;
        }
        return Err(format!("{key} is not a field for {action}"));
    }
    for key in ["--day", "--to", "--instance", "--scheduled", "--due"] {
        if let Some(value) = options.get(key) {
            if value == "none" && ["--scheduled", "--due"].contains(&key) && action == "--edit" {
                continue;
            }
            validate_day(key, value)?;
        }
    }
    if let Some(priority) = options.get("--priority")
        && !["none", "low", "normal", "high"].contains(&priority)
    {
        return Err("--priority must be none, low, normal, or high".into());
    }
    if action == "--move" && (options.has("--to") == options.has("--float")) {
        return Err("--move requires exactly one of --to YYYY-MM-DD or --float".into());
    }
    if options.has("--instance") && options.has("--float") {
        return Err("--float applies to the entire task; omit --instance".into());
    }
    if action == "--log-time" {
        let raw = options
            .get("--minutes")
            .ok_or("--log-time requires --minutes N")?;
        let minutes = raw
            .parse::<u32>()
            .map_err(|_| "--minutes must be whole positive minutes".to_owned())?;
        if minutes == 0 {
            return Err("--minutes must be positive".into());
        }
    }
    if action == "--add"
        && options
            .get("--add")
            .is_none_or(|title| title.trim().is_empty())
    {
        return Err("--add needs a nonempty title".into());
    }
    if action == "--edit" && !allowed.iter().any(|key| options.has(key)) {
        return Err("--edit requires at least one field; use --help".into());
    }
    // Defaults are attached only after validation so accidental flags cannot write.
    options
        .0
        .entry("--day".into())
        .or_insert_with(|| vec![clock.today().to_string()]);
    Ok(options)
}

fn validate_day(key: &str, value: &str) -> Result<(), String> {
    let parsed = NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| format!("{key} must be YYYY-MM-DD, got {value:?}"))?;
    if parsed.to_string() != value {
        return Err(format!("{key} must be YYYY-MM-DD, got {value:?}"));
    }
    Ok(())
}

struct Headless<'a> {
    engine: Engine<FilesystemStorage>,
    clock: &'a Clock,
}
impl Headless<'_> {
    fn call(&self, mut request: Value) -> Result<Value, String> {
        let object = request
            .as_object_mut()
            .ok_or("Protocol request must be a JSON object")?;
        object
            .entry("version")
            .or_insert(json!(daylight_protocol::VERSION));
        object
            .entry("today")
            .or_insert(json!(self.clock.today().to_string()));
        object
            .entry("timestamp")
            .or_insert(json!(self.clock.timestamp()));
        let response = daylight_protocol::dispatch(&self.engine, request);
        if response["ok"] == true {
            Ok(response)
        } else {
            Err(response.to_string())
        }
    }
}

fn edit_fields(options: &Options) -> Map<String, Value> {
    let mut fields = Map::new();
    for (flag, key) in [
        ("--scheduled", "scheduled"),
        ("--due", "due"),
        ("--parent", "parent_id"),
        ("--body", "body"),
        ("--priority", "priority"),
    ] {
        if let Some(value) = options.get(flag) {
            fields.insert(
                key.into(),
                if value == "none" && ["scheduled", "due", "parent_id"].contains(&key) {
                    Value::Null
                } else {
                    json!(value)
                },
            );
        }
    }
    if options.has("--float") || options.has("--open") {
        fields.insert("floating".into(), json!(options.has("--float")));
    }
    let labels = options
        .get("--labels")
        .map(daylight_core::creation::parse_capture_labels);
    for (flag, key, capture) in [
        ("--tag", "tags", labels.as_ref().map(|labels| &labels.tags)),
        (
            "--project",
            "projects",
            labels.as_ref().map(|labels| &labels.projects),
        ),
        (
            "--context",
            "contexts",
            labels.as_ref().map(|labels| &labels.contexts),
        ),
    ] {
        if options.has(flag) || capture.is_some() {
            let mut list = options.list(flag).unwrap_or_default();
            for label in capture.into_iter().flatten() {
                if !list.contains(label) {
                    list.push(label.clone());
                }
            }
            fields.insert(key.into(), json!(list));
        }
    }
    fields
}

fn execute(args: &[String], clock: &Clock) -> Result<Value, String> {
    let options = parse(args, clock)?;
    // Validate arbitrary JSON before even opening the vault.
    let protocol = options
        .get("--request")
        .map(|raw| {
            let request: Value =
                serde_json::from_str(raw).map_err(|error| format!("--request: {error}"))?;
            if !request.is_object() || !request["op"].is_string() {
                return Err("--request needs an object with an op string".to_owned());
            }
            Ok(request)
        })
        .transpose()?;
    let vault = crate::resolve_vault(args)?;
    // --vault=DIR is accepted by this parser as well as the usual two-argument form.
    let vault = options.get("--vault").unwrap_or(&vault);
    let storage = FilesystemStorage::open(vault)
        .map_err(|error| format!("cannot open vault {vault}: {error}"))?;
    let client = Headless {
        engine: Engine::new(storage),
        clock,
    };
    client.call(json!({"op":"refresh"}))?;
    let day = options.get("--day").unwrap();
    let action = options.action().unwrap_or("--list");
    match action {
        "--add" => {
            let mut request = Value::Object(edit_fields(&options));
            request["op"] = json!("add_task");
            request["title"] = json!(options.get("--add").unwrap());
            if !options.has("--scheduled") && !options.has("--float") { request["scheduled"] = json!(day); }
            if let Some(rule) = options.get("--recurrence") { request["recurrence"] = json!(rule); }
            client.call(request)
        }
        "--edit" => {
            let mut id = options.get("--edit").unwrap().to_owned();
            let original_id = id.clone();
            let mut renamed = None;
            // Date/flag validation happens before rename; each operation is a verified engine write.
            if let Some(title) = options.get("--title") {
                let result = client.call(json!({"op":"rename", "id":id, "title":title}))?;
                id = result["result"]["document"]["id"].as_str().ok_or("Rename did not publish the new document")?.to_owned();
                renamed = Some(result);
            }
            let mut fields = edit_fields(&options);
            if fields.is_empty() { return renamed.ok_or_else(|| "No fields supplied".into()); }
            fields.insert("kind".into(), json!("edit"));
            if renamed.is_some() {
                let mut result = client.call(json!({"op":"apply", "id":id, "command":fields})).map_err(|error| format!("Renamed to {id:?}; subsequent edit failed: {error}"))?;
                result["result"]["renamed_from"] = json!(original_id);
                Ok(result)
            } else { client.call(json!({"op":"apply", "id":id, "command":fields})) }
        }
        "--move" => {
            let command = if options.has("--float") { json!({"kind":"edit", "floating":true}) }
                else { json!({"kind":"move", "target":options.get("--to").unwrap(), "instance_date":options.get("--instance")}) };
            client.call(json!({"op":"apply", "id":options.get("--move").unwrap(), "command":command}))
        }
        "--log-time" => client.call(json!({"op":"apply", "id":options.get("--log-time").unwrap(), "command":{"kind":"append_time", "date":day, "minutes":options.get("--minutes").unwrap().parse::<u32>().unwrap(), "note":options.get("--note")}})),
        "--complete" | "--incomplete" => client.call(json!({"op":"apply", "id":options.get(action).unwrap(), "command":{"kind":if action == "--complete" { "complete" } else { "uncomplete" }, "date":day}})),
        "--document" => client.call(json!({"op":"document", "id":options.get("--document").unwrap()})),
        "--request" => client.call(protocol.unwrap()),
        _ => {
            let mut response = client.call(json!({"op":"snapshot", "day":day, "range":"week"}))?;
            if options.has("--float") {
                if let Some(rows) = response["result"]["rows"].as_array_mut() { rows.retain(|row| row["floating"] == true); }
                response["result"]["float_only"] = json!(true);
            }
            Ok(response)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn invoke(vault: &std::path::Path, args: &[&str]) -> Result<Value, String> {
        let mut command = vec!["--vault".to_owned(), vault.to_string_lossy().into_owned()];
        command.extend(args.iter().map(|arg| (*arg).to_owned()));
        execute(
            &command,
            &Clock::Fixed {
                today: NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
                timestamp: "2026-12-10T12:00:00-05:00".into(),
            },
        )
    }
    #[test]
    fn agent_can_capture_read_log_edit_and_move_a_float_subtask_without_a_terminal() {
        let dir = tempfile::tempdir().unwrap();
        invoke(dir.path(), &["--add", "Parent"]).unwrap();
        invoke(
            dir.path(),
            &[
                "--add",
                "Child",
                "--parent",
                "Parent.md",
                "--float",
                "--body",
                "Original",
            ],
        )
        .unwrap();
        let floats = invoke(dir.path(), &["--list", "--float"]).unwrap();
        assert_eq!(floats["result"]["rows"].as_array().unwrap().len(), 1);
        assert_eq!(floats["result"]["rows"][0]["parent_id"], "Parent.md");
        invoke(
            dir.path(),
            &[
                "--log-time",
                "Child.md",
                "--minutes",
                "25",
                "--day",
                "2026-12-09",
            ],
        )
        .unwrap();
        invoke(
            dir.path(),
            &[
                "--edit",
                "Child.md",
                "--body",
                "Changed",
                "--priority",
                "high",
            ],
        )
        .unwrap();
        invoke(dir.path(), &["--move", "Child.md", "--to", "2026-12-08"]).unwrap();
        let document = invoke(dir.path(), &["--document", "Child.md"]).unwrap();
        let raw = document["result"]["raw"].as_str().unwrap();
        assert!(raw.contains("2026-12-08") && raw.contains("25") && raw.contains("high"));
        assert_eq!(document["result"]["body"], "Changed");
        let no_floats = invoke(dir.path(), &["--float"]).unwrap();
        assert!(no_floats["result"]["rows"].as_array().unwrap().is_empty());
        invoke(dir.path(), &["--move", "Child.md", "--float"]).unwrap();
        invoke(
            dir.path(),
            &["--complete", "Child.md", "--day", "2026-12-09"],
        )
        .unwrap();
        invoke(
            dir.path(),
            &["--incomplete", "Child.md", "--day", "2026-12-09"],
        )
        .unwrap();
    }
    #[test]
    fn invalid_flags_do_not_partially_rename_or_write() {
        let dir = tempfile::tempdir().unwrap();
        invoke(dir.path(), &["--add", "Task"]).unwrap();
        let before = std::fs::read(dir.path().join("Task.md")).unwrap();
        for flags in [
            vec![
                "--edit",
                "Task.md",
                "--title",
                "Other",
                "--due",
                "yesterday",
            ],
            vec!["--move", "Task.md", "--float", "--to", "2026-12-09"],
            vec!["--log-time", "Task.md", "--minutes", "0"],
            vec!["--add", "Other", "--typo"],
            vec!["--edit", "Task.md"],
            vec!["--list", "--body", "oops"],
        ] {
            assert!(invoke(dir.path(), &flags).is_err(), "{flags:?}");
            assert_eq!(std::fs::read(dir.path().join("Task.md")).unwrap(), before);
            assert!(!dir.path().join("Other.md").exists());
        }
    }
    #[test]
    fn read_only_day_query_keeps_recurring_document_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let raw = "---\ntags: [task]\nstatus: open\nrecurrence: DTSTART:20261201;FREQ=DAILY\nscheduled: 2026-12-01\n---\nKeep me\n";
        std::fs::write(dir.path().join("Repeat.md"), raw).unwrap();
        let result = invoke(dir.path(), &["--day", "2026-12-10"]).unwrap();
        assert_eq!(result["result"]["day"], "2026-12-10");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("Repeat.md")).unwrap(),
            raw
        );
    }
    #[test]
    fn edit_rename_retargets_children_and_clears_requested_fields_only() {
        let dir = tempfile::tempdir().unwrap();
        invoke(
            dir.path(),
            &["--add", "Parent", "--due", "2026-12-12", "--tag", "keep"],
        )
        .unwrap();
        invoke(dir.path(), &["--add", "Child", "--parent", "Parent.md"]).unwrap();
        invoke(
            dir.path(),
            &["--edit", "Parent.md", "--title", "Renamed", "--due", "none"],
        )
        .unwrap();
        let child = invoke(dir.path(), &["--document", "Child.md"]).unwrap();
        assert!(
            child["result"]["raw"]
                .as_str()
                .unwrap()
                .contains("Renamed.md")
        );
        let parent = invoke(dir.path(), &["--document", "Renamed.md"]).unwrap();
        let raw = parent["result"]["raw"].as_str().unwrap();
        assert!(raw.contains("keep") && !raw.contains("due:"));
    }
}
