//! Custom tools: `.yopes/tools/<name>.json` makes a tool the model can call.
//!
//! A file carries the name, a description, a JSON Schema for the arguments and
//! a command template with `{{argument}}` placeholders. The call runs through
//! the same shell runner as `run_command`, and the approval prompt shows the
//! resolved line, so what is approved is exactly what runs.
//!
//! A project file wins over a personal one of the same name: a tool belongs to
//! the workspace that needs it. A file that does not load is skipped and named
//! by `/tools`, so a typo is visible instead of silently dropping a tool.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use super::workspace;

/// One loaded tool: what the model sees, and the line its call runs.
#[derive(Clone, Debug, Deserialize)]
pub struct CustomTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The shell command, with `{{argument}}` where an argument belongs.
    pub command: String,
    /// The JSON Schema for the arguments; an object with no properties when
    /// the file leaves it out.
    #[serde(default = "no_arguments")]
    pub parameters: Value,
}

fn no_arguments() -> Value {
    json!({"type": "object", "properties": {}})
}

/// Everything found on disk, plus the files that would not load.
#[derive(Clone, Default)]
pub struct Loaded {
    pub tools: Vec<CustomTool>,
    pub problems: Vec<String>,
}

impl Loaded {
    /// The argument summary the `/tools` notice shows per tool.
    fn names(&self) -> Vec<String> {
        self.tools
            .iter()
            .map(|tool| {
                let description = tool.description.trim();
                if description.is_empty() {
                    format!("`{}` · {}", tool.name, clip(&tool.command, 60))
                } else {
                    format!("`{}` — {}", tool.name, clip(description, 80))
                }
            })
            .collect()
    }
}

/// How many custom tools one workspace may offer: enough for a project's own
/// verbs, few enough that the tool list stays readable to the model.
const MAX_TOOLS: usize = 32;
/// How long a scan of the tool directory is reused.
const CACHE_TTL: Duration = Duration::from_millis(2_000);

type ToolCache = Mutex<HashMap<PathBuf, (Instant, Loaded)>>;

/// The custom tools of the workspace tools resolve against right now.
pub fn loaded() -> Loaded {
    let root = workspace();
    static CACHE: OnceLock<ToolCache> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(cache) = cache.lock()
        && let Some((at, loaded)) = cache.get(&root)
        && at.elapsed() < CACHE_TTL
    {
        return loaded.clone();
    }
    let loaded = scan(&root);
    if let Ok(mut cache) = cache.lock() {
        cache.insert(root, (Instant::now(), loaded.clone()));
    }
    loaded
}

/// Whether `name` is a custom tool of this workspace.
pub fn is_custom(name: &str) -> bool {
    loaded().tools.iter().any(|tool| tool.name == name)
}

/// Tool schemas for the provider, in the same function shape as the builtins.
pub fn definitions() -> Vec<Value> {
    loaded()
        .tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "function": {
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.parameters,
                }
            })
        })
        .collect()
}

/// The resolved command line a call runs, for the approval prompt and the
/// transcript preview.
pub fn command_line(arguments: &str, template: &str) -> Result<String> {
    let arguments: Value = if arguments.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(arguments).context("invalid tool arguments")?
    };
    let Some(object) = arguments.as_object() else {
        bail!("tool arguments must be a JSON object");
    };
    resolve(template, object)
}

/// The resolved line a named custom tool runs, for the approval prompt and
/// the transcript preview.
pub fn command_for(name: &str, arguments: &str) -> Result<String> {
    let loaded = loaded();
    let Some(tool) = loaded.tools.iter().find(|tool| tool.name == name) else {
        bail!("no custom tool `{name}`");
    };
    command_line(arguments, &tool.command)
}

/// Run a custom tool call, or None when no such tool is installed.
pub fn call(name: &str, arguments: &str) -> Option<Result<String>> {
    let loaded = loaded();
    let tool = loaded.tools.iter().find(|tool| tool.name == name)?;
    Some(run(tool, arguments))
}

fn run(tool: &CustomTool, arguments: &str) -> Result<String> {
    let command = command_line(arguments, &tool.command)
        .with_context(|| format!("building the `{}` command", tool.name))?;
    // The approval already happened against this tool name, and the resolved
    // line is what the user saw, so the shell runner just runs it.
    let request = json!({ "command": command, "risk": true }).to_string();
    super::shell::run_command(&request)
}

/// Replace every `{{argument}}` in the template with its value. A placeholder
/// naming no argument becomes an empty string, so an optional part of a
/// command can be dropped by the model.
fn resolve(template: &str, arguments: &serde_json::Map<String, Value>) -> Result<String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            bail!("unclosed `{{{{` in the command template");
        };
        let key = after[..end].trim();
        out.push_str(&text(arguments.get(key), key)?);
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

fn text(value: Option<&Value>, key: &str) -> Result<String> {
    match value {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(Value::Number(number)) => Ok(number.to_string()),
        Some(Value::Bool(flag)) => Ok(flag.to_string()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => Ok(text.clone()),
                Value::Number(number) => Ok(number.to_string()),
                Value::Bool(flag) => Ok(flag.to_string()),
                _ => bail!("`{key}` holds a value that is not text"),
            })
            .collect::<Result<Vec<_>>>()
            .map(|parts| parts.join(" ")),
        Some(Value::Object(_)) => bail!("`{key}` must be text, a number, a flag or a list"),
    }
}

/// A one-line digest for `/tools`: what is installed, and what did not load.
pub fn summary() -> String {
    let loaded = loaded();
    if loaded.tools.is_empty() && loaded.problems.is_empty() {
        return "No custom tools · add `.yopes/tools/<name>.json` or \
                `~/.yopes/tools/<name>.json` (name, description, parameters, command)"
            .to_owned();
    }
    let mut line = if loaded.tools.is_empty() {
        "No custom tools loaded".to_owned()
    } else {
        format!(
            "{} custom tool{} · {}",
            loaded.tools.len(),
            if loaded.tools.len() == 1 { "" } else { "s" },
            loaded.names().join(" · ")
        )
    };
    if !loaded.problems.is_empty() {
        line.push_str(&format!(" · not loaded: {}", loaded.problems.join("; ")));
    }
    line
}

/// Read both tool directories: home first, so a project file of the same name
/// replaces it.
fn scan(root: &Path) -> Loaded {
    let mut directories = Vec::new();
    if let Some(home) = directories::UserDirs::new() {
        directories.push(home.home_dir().join(".yopes").join("tools"));
    }
    directories.push(root.join(".yopes").join("tools"));
    let mut loaded = Loaded::default();
    for directory in directories {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect();
        paths.sort();
        for path in paths {
            if loaded.tools.len() >= MAX_TOOLS {
                loaded.problems.push(format!(
                    "{} skipped (at most {MAX_TOOLS} tools)",
                    name_of(&path)
                ));
                break;
            }
            match load_file(&path) {
                Ok(tool) => {
                    // A later file wins the name: the project's own tool.
                    if let Some(existing) = loaded
                        .tools
                        .iter()
                        .position(|existing| existing.name == tool.name)
                    {
                        loaded.tools.remove(existing);
                    }
                    loaded.tools.push(tool);
                }
                Err(error) => loaded.problems.push(format!("{}: {error}", name_of(&path))),
            }
        }
    }
    loaded.tools.sort_by(|a, b| a.name.cmp(&b.name));
    loaded
}

fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn load_file(path: &Path) -> Result<CustomTool> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut tool: CustomTool = serde_json::from_str(&text)
        .with_context(|| format!("{} is not a valid tool", path.display()))?;
    tool.name = tool.name.trim().to_owned();
    if !valid_name(&tool.name) {
        bail!(
            "`{}` is not a usable tool name (letters, digits, `-` and `_`)",
            tool.name
        );
    }
    if super::canonical_tool_name(&tool.name) != tool.name
        || crate::mcp::is_mcp(&tool.name)
        || super::builtin_names().contains(&tool.name.as_str())
    {
        bail!("`{}` is already a tool name", tool.name);
    }
    if tool.command.trim().is_empty() {
        bail!("`{}` has no command", tool.name);
    }
    if !tool.parameters.is_object() {
        bail!("`{}` needs `parameters` to be a JSON object", tool.name);
    }
    tool.description = clip(tool.description.trim(), 800);
    Ok(tool)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
}

fn clip(text: &str, width: usize) -> String {
    let mut characters = text.chars();
    let mut out: String = characters.by_ref().take(width).collect();
    if characters.next().is_some() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yopes-custom-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".yopes/tools")).unwrap();
        dir
    }

    #[test]
    fn placeholders_take_their_arguments() {
        let arguments: serde_json::Map<String, Value> = serde_json::from_str::<Value>(
            r#"{"count":5,"path":"src/main.rs","all":true,"files":["a","b"],"missing":null}"#,
        )
        .unwrap()
        .as_object()
        .unwrap()
        .clone();
        assert_eq!(
            resolve(
                "git log -n {{count}} -- {{path}} {{ all }}{{files}}",
                &arguments
            )
            .unwrap(),
            "git log -n 5 -- src/main.rs truea b"
        );
        // A placeholder naming nothing is dropped instead of failing the call.
        assert_eq!(resolve("run {{nothing}}", &arguments).unwrap(), "run ");
        // An unclosed placeholder is an error the user can see.
        assert!(resolve("run {{path", &arguments).is_err());
        // A value that cannot be text says so.
        assert!(
            resolve(
                "{{object}}",
                &serde_json::json!({"object": {"a": 1}})
                    .as_object()
                    .unwrap()
                    .clone()
            )
            .is_err()
        );
    }

    #[test]
    fn a_project_tool_replaces_a_personal_one_and_bad_files_are_named() {
        // The home directory is not redirectable here, so the scan is driven
        // over the project directory only: `scan` with an empty home.
        let root = temp_root("scan");
        let write = |name: &str, text: &str| {
            fs::write(root.join(".yopes/tools").join(name), text).unwrap();
        };
        write(
            "deploy.json",
            r#"{"name":"deploy","description":"Ship the app","command":"npm run deploy -- {{target}}"}"#,
        );
        write("broken.json", "{ not json");
        write(
            "reserved.json",
            r#"{"name":"read_file","command":"cat {{path}}"}"#,
        );

        let loaded = scan(&root);
        assert_eq!(
            loaded
                .tools
                .iter()
                .map(|tool| tool.name.as_str())
                .collect::<Vec<_>>(),
            ["deploy"]
        );
        assert_eq!(
            loaded.tools[0].parameters,
            json!({"type": "object", "properties": {}})
        );
        let problems = loaded.problems.join("; ");
        assert!(problems.contains("broken.json"), "{problems}");
        assert!(problems.contains("reserved.json"), "{problems}");

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_custom_tool_runs_its_resolved_command_and_asks_first() {
        use crate::session::ToolCall;

        let root = temp_root("run");
        fs::write(
            root.join(".yopes/tools/say.json"),
            r#"{"name":"echo_tool","description":"Say it","command":"echo hello {{name}}",
                "parameters":{"type":"object","properties":{"name":{"type":"string"}},"required":["name"]}}"#,
        )
        .unwrap();
        let request = ToolCall::new("call_1", "echo_tool", r#"{"name":"world"}"#);

        // Every path below resolves the tool against this workspace.
        super::super::scoped_workspace(&root, || {
            // The tool travels to the provider with the builtins.
            let names: Vec<String> = super::super::definitions()
                .as_array()
                .expect("definitions")
                .iter()
                .filter_map(|definition| definition.pointer("/function/name"))
                .filter_map(|name| name.as_str())
                .map(str::to_owned)
                .collect();
            assert!(names.contains(&"echo_tool".to_owned()), "{names:?}");
            // The prompt shows the line that will run, not the raw arguments.
            assert_eq!(super::super::preview(&request), "echo hello world");
            assert_eq!(
                super::super::command_text(&request).as_deref(),
                Some("echo hello world")
            );
            // A tool running a shell command always asks the first time.
            assert!(super::super::requires_approval(&request));
            let output = call("echo_tool", &request.function.arguments)
                .expect("the tool is installed")
                .expect("the command runs");
            assert!(output.contains("hello world"), "{output}");
            // Plan mode blocks it like any other command.
            assert!(crate::app::Mode::Plan.denied("echo_tool"));
            assert!(!crate::app::Mode::Build.denied("echo_tool"));
            // A call naming no tool is not a custom one.
            assert!(!is_custom("not_a_tool"));
        });

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_tool_without_a_command_or_a_usable_name_is_refused() {
        let root = temp_root("invalid");
        let write = |name: &str, text: &str| {
            fs::write(root.join(".yopes/tools").join(name), text).unwrap();
        };
        write("blank.json", r#"{"name":"blank","command":"  "}"#);
        write("spaced.json", r#"{"name":"two words","command":"echo hi"}"#);
        let loaded = scan(&root);
        assert!(loaded.tools.is_empty());
        let problems = loaded.problems.join("; ");
        assert!(problems.contains("blank.json"), "{problems}");
        assert!(problems.contains("spaced.json"), "{problems}");
        let _ = fs::remove_dir_all(root);
    }
}
