//! The slash-command palette: the table the composer matches against and
//! the completion rules built from it.
//!
//! The table stays short on purpose: related actions live under one command
//! (`/session`, `/provider`, `/set`) instead of a dozen one-word entries, so
//! the palette fits on one screen and each verb has one obvious home.

pub(crate) const EFFORT_CHOICES: &str = "Usage: /set effort off|none|low|medium|high|max";

/// The keys `/set` accepts, so an unknown one can list them.
pub(crate) const SET_KEYS: &str = "tools, theme, border, motion, weather, websearch, system, compact, effort, discord, music, \
     image-endpoint, chat-endpoint, http2, proxy, ca, header";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub argument: Option<&'static str>,
}

impl CommandSpec {
    pub fn display_name(self) -> String {
        self.argument.map_or_else(
            || self.name.to_owned(),
            |argument| format!("{} [{argument}]", self.name),
        )
    }

    pub(crate) fn completion(self) -> String {
        if self.argument.is_some() {
            format!("{} ", self.name)
        } else {
            self.name.to_owned()
        }
    }
}

pub const COMMANDS: [CommandSpec; 25] = [
    CommandSpec {
        name: "/help",
        description: "Show keys, commands and the version",
        argument: None,
    },
    CommandSpec {
        name: "/music",
        description: "Toggle music sidebar or play/pause/stop/next (needs yt-dlp)",
        argument: Some("query"),
    },
    CommandSpec {
        name: "/session",
        description: "Sessions and tabs: list, search, new, tab, rename, close, next, prev, 1-9",
        argument: Some("action"),
    },
    CommandSpec {
        name: "/new",
        description: "Start a new session",
        argument: None,
    },
    CommandSpec {
        name: "/provider",
        description: "Connect, disconnect, or pick a model",
        argument: Some("action"),
    },
    CommandSpec {
        name: "/models",
        description: "Pick a model, or switch by name",
        argument: Some("name"),
    },
    CommandSpec {
        name: "/set",
        description: "Change a setting: tools, theme, weather, system, compact, effort",
        argument: Some("key"),
    },
    CommandSpec {
        name: "/settings",
        description: "Every setting, in pages, with a screen for each one",
        argument: None,
    },
    CommandSpec {
        name: "/generate",
        description: "Generate an image into the workspace",
        argument: Some("prompt"),
    },
    CommandSpec {
        name: "/stats",
        description: "Tokens used across every run, with a 3-month heatmap",
        argument: None,
    },
    CommandSpec {
        name: "/run",
        description: "Run a shell command in workspace",
        argument: Some("command"),
    },
    CommandSpec {
        name: "/cd",
        description: "Change the working directory",
        argument: Some("path"),
    },
    CommandSpec {
        name: "/agents",
        description: "View subagent responses from delegate calls",
        argument: None,
    },
    CommandSpec {
        name: "/skills",
        description: "List installed skills, or add one with /skills add",
        argument: None,
    },
    CommandSpec {
        name: "/tools",
        description: "List the custom tools in .yopes/tools and what did not load",
        argument: None,
    },
    CommandSpec {
        name: "/mcp",
        description: "MCP servers: list their state, or reload the config",
        argument: Some("action"),
    },
    CommandSpec {
        name: "/revert",
        description: "Edit and re-run a previous prompt",
        argument: None,
    },
    CommandSpec {
        name: "/timeline",
        description: "Jump to a previous prompt in the transcript",
        argument: None,
    },
    CommandSpec {
        name: "/goal",
        description: "Set the objective the model must reach no matter what",
        argument: Some("goal"),
    },
    CommandSpec {
        name: "/compact",
        description: "Summarize older turns now",
        argument: None,
    },
    CommandSpec {
        name: "/copy",
        description: "Copy the last reply, or the nth one back, as plain text",
        argument: Some("n"),
    },
    CommandSpec {
        name: "/export",
        description: "Copy the transcript as Markdown, or save it to a new file",
        argument: Some("file"),
    },
    CommandSpec {
        name: "/fork",
        description: "Copy this session into a new tab",
        argument: None,
    },
    CommandSpec {
        name: "/init",
        description: "Have the model draft an AGENTS.md for this workspace",
        argument: None,
    },
    CommandSpec {
        name: "/quit",
        description: "Save and exit",
        argument: None,
    },
];

pub(crate) fn matching_commands(value: &str) -> Vec<&'static CommandSpec> {
    if !value.starts_with('/') || value.chars().any(char::is_whitespace) {
        return Vec::new();
    }
    let query = value[1..].to_ascii_lowercase();
    COMMANDS
        .iter()
        .filter(|command| command.name[1..].starts_with(query.as_str()))
        .collect()
}

/// One row of the command palette: a command name, or an argument for the
/// command already typed in the composer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Suggestion {
    /// What the row shows: the command, or the argument word.
    pub label: String,
    /// What the composer holds after Tab or Enter.
    pub completion: String,
    pub description: String,
    /// A command runs on Enter; an argument only completes, because the line
    /// is still incomplete.
    pub submit: bool,
}

/// The words a command takes, keyed by the command and its words so far. The
/// palette offers them once the command name and a space are typed, so no
/// usage line has to be memorised before the first use.
fn argument_words(command: &str, words: &[&str]) -> Vec<(String, &'static str)> {
    let list = |entries: &[(&str, &'static str)]| -> Vec<(String, &'static str)> {
        entries
            .iter()
            .map(|(word, description)| ((*word).to_owned(), *description))
            .collect()
    };
    match (command, words) {
        ("/set", []) => list(&[
            ("tools", "Permission mode for tool calls"),
            ("theme", "Color palette, including rgb"),
            ("border", "Frame style: rounded, square, double or thick"),
            ("motion", "Animation level: auto, full, calm or still"),
            (
                "weather",
                "Rain, clouds and sun in theme auto: /set weather <city>",
            ),
            (
                "websearch",
                "Web search provider: auto, tavily, exa, duckduckgo or off",
            ),
            ("system", "Custom system prompt"),
            ("compact", "Automatic context compaction"),
            ("effort", "Reasoning effort"),
            (
                "discord",
                "Discord Rich Presence: on with the shared application",
            ),
            (
                "image-endpoint",
                "Endpoint /generate posts to, when it is not the provider's own",
            ),
            (
                "chat-endpoint",
                "Endpoint chat mode calls, with the provider's model and key",
            ),
        ]),
        ("/set", ["chat-endpoint"]) => list(&[
            ("default", "The connected provider's own base URL"),
            ("<url>", "Full URL chat mode calls, http:// or https://"),
        ]),
        ("/set", ["image-endpoint"]) => list(&[
            (
                "default",
                "The connected provider's <base>/images/generations",
            ),
            ("<url>", "Full URL of the image API, http:// or https://"),
        ]),
        ("/set", ["tools"]) => list(&[
            ("on", "Edits run automatically; risky commands ask"),
            ("yolo", "Every command and edit runs without asking"),
            ("ask", "Every risky command asks first"),
            ("off", "Tools are not offered to the model"),
            (
                "dangerous",
                "Everything runs unattended, computer_use included",
            ),
        ]),
        ("/set", ["theme"]) => crate::theme::list()
            .into_iter()
            .map(|name| (name.to_owned(), "Color palette"))
            .collect(),
        ("/set", ["effort"]) => list(&[
            ("off", "Provider default"),
            ("low", "Low reasoning effort"),
            ("medium", "Medium reasoning effort"),
            ("high", "High reasoning effort"),
            ("max", "Maximum reasoning effort"),
        ]),
        ("/set", ["compact"]) => list(&[
            ("on", "Summarize history when the context fills"),
            ("off", "Never compact automatically"),
        ]),
        ("/set", ["websearch"]) => list(&[
            ("auto", "Keyed providers in turn, DuckDuckGo last"),
            ("tavily", "Tavily only · needs TAVILY_API_KEY"),
            ("exa", "Exa only · needs EXA_API_KEY"),
            ("duckduckgo", "DuckDuckGo lite, no key needed"),
            ("off", "Hide web_search from the model"),
        ]),
        ("/set", ["discord"]) => list(&[
            ("off", "Presence off: no socket, nothing sent"),
            ("on", "Shared YopesCLI application"),
            ("<id>", "Discord application id from the developer portal"),
        ]),
        ("/mcp", []) => list(&[
            ("list", "Servers, their state and their setup"),
            ("reload", "Re-read mcp.json and restart every server"),
        ]),
        ("/provider", []) => list(&[
            ("connect", "Connect a provider or a custom endpoint"),
            ("disconnect", "Forget a saved provider"),
            ("models", "Pick a model"),
        ]),
        ("/session", []) => list(&[
            ("list", "Load a saved session"),
            (
                "search",
                "Find a saved session by what was said in it: /session search <words>",
            ),
            ("new", "Start a fresh session"),
            ("tab", "Open a new tab"),
            ("rename", "Rename this session"),
            ("close", "Close this tab"),
            ("next", "Next tab"),
            ("prev", "Previous tab"),
        ]),
        _ => Vec::new(),
    }
}

/// Argument suggestions for the line being typed: the trailing word is the
/// one completed, so `/set theme da` offers `dark`.
pub(crate) fn argument_suggestions(value: &str) -> Vec<Suggestion> {
    let Some((command, rest)) = value.split_once(' ') else {
        return Vec::new();
    };
    if !command.starts_with('/') {
        return Vec::new();
    }
    let (head, word) = match rest.rsplit_once(' ') {
        Some((head, word)) => (head, word),
        None => ("", rest),
    };
    let words: Vec<&str> = if head.is_empty() {
        Vec::new()
    } else {
        head.split(' ').collect()
    };
    let prefix = word.to_ascii_lowercase();
    argument_words(command, &words)
        .into_iter()
        .filter(|(candidate, _)| candidate.starts_with(&prefix))
        .map(|(candidate, description)| {
            let mut completion = format!("{command} ");
            for word in &words {
                completion.push_str(word);
                completion.push(' ');
            }
            completion.push_str(&candidate);
            Suggestion {
                label: candidate,
                completion,
                description: description.to_owned(),
                submit: false,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{COMMANDS, matching_commands};
    use crate::app::turn::tests::test_app;

    fn command_names(value: &str) -> Vec<&'static str> {
        matching_commands(value)
            .iter()
            .map(|command| command.name)
            .collect()
    }

    #[test]
    fn theme_setting_shows_the_active_theme_and_switches() {
        let mut app = test_app();
        app.command("/set theme");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.starts_with("Theme:"))
        );
        app.command("/set theme dark");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("Theme: dark"))
        );
    }

    #[test]
    fn weather_is_off_until_a_city_is_saved() {
        let mut app = test_app();
        app.command("/set weather");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.starts_with("Weather: off"))
        );
    }

    #[test]
    fn palette_matches_command_prefixes() {
        assert_eq!(
            command_names("/"),
            vec![
                "/help",
                "/music",
                "/session",
                "/new",
                "/provider",
                "/models",
                "/set",
                "/settings",
                "/generate",
                "/stats",
                "/run",
                "/cd",
                "/agents",
                "/skills",
                "/tools",
                "/mcp",
                "/revert",
                "/timeline",
                "/goal",
                "/compact",
                "/copy",
                "/export",
                "/fork",
                "/init",
                "/quit",
            ]
        );
        assert_eq!(command_names("/c"), vec!["/cd", "/compact", "/copy"]);
        assert_eq!(command_names("/m"), vec!["/music", "/models", "/mcp"]);
        assert_eq!(command_names("/n"), vec!["/new"]);
        assert_eq!(command_names("/e"), vec!["/export"]);
        assert_eq!(command_names("/f"), vec!["/fork"]);
        assert_eq!(command_names("/i"), vec!["/init"]);
        assert_eq!(command_names("/r"), vec!["/run", "/revert"]);
        assert_eq!(command_names("/g"), vec!["/generate", "/goal"]);
        assert_eq!(
            command_names("/s"),
            vec!["/session", "/set", "/settings", "/stats", "/skills"]
        );
        assert_eq!(command_names("/p"), vec!["/provider"]);
        assert_eq!(command_names("/a"), vec!["/agents"]);
        assert_eq!(command_names("/q"), vec!["/quit"]);
        assert_eq!(command_names("/t"), vec!["/tools", "/timeline"]);
        // The query is matched case-insensitively against the name.
        assert_eq!(command_names("/MO"), vec!["/models"]);
        assert!(command_names("/model gpt").is_empty());
        assert!(command_names("hello").is_empty());
    }

    #[test]
    fn music_is_hidden_from_the_palette_until_it_is_enabled() {
        let mut app = test_app();
        app.input.set("/".to_owned());
        let labels = |app: &crate::app::App| {
            app.palette_matches()
                .into_iter()
                .map(|row| row.label)
                .collect::<Vec<_>>()
        };
        assert!(!labels(&app).iter().any(|row| row == "/music [query]"));

        app.music_enabled = true;
        assert!(labels(&app).iter().any(|row| row == "/music [query]"));
    }

    #[test]
    fn completing_a_folder_keeps_the_palette_open_for_the_files_inside() {
        let root = crate::temp::unique_dir("yopes-palette-folder");
        std::fs::create_dir_all(root.join("src/app")).unwrap();
        std::fs::write(root.join("src/app/main.rs"), "").unwrap();
        let mut app = test_app();
        app.working_dir = root.clone();

        app.input.set("look at @s".to_owned());
        let row = app.palette_complete().expect("a folder row");
        assert_eq!(row.label, "src/");
        assert_eq!(app.input.value, "look at @src/");
        // The slash keeps the palette up: the level inside it is listed next.
        assert!(app.palette_open(), "the palette stays open on a folder");
        let labels: Vec<String> = app
            .palette_matches()
            .into_iter()
            .map(|row| row.label)
            .collect();
        assert_eq!(labels, vec!["src/app/".to_owned()], "{labels:?}");

        // A file closes it again, and the text past it stops completing.
        app.input.set("look at @src/app/m".to_owned());
        let row = app.palette_complete().expect("a file row");
        assert_eq!(row.label, "src/app/main.rs");
        assert_eq!(app.input.value, "look at @src/app/main.rs ");
        assert!(!app.palette_open());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn tools_reports_the_custom_tools_instead_of_a_usage_error() {
        let mut app = test_app();
        app.command("/tools");
        let notice = app
            .notice
            .as_ref()
            .map(|notice| notice.message.clone())
            .unwrap_or_default();
        assert!(notice.to_lowercase().contains("tool"), "{notice}");
    }

    #[test]
    fn copy_takes_the_newest_reply_or_the_nth_one_back() {
        use crate::app::Action;
        use crate::session::{Message, Role};

        let mut app = test_app();
        app.command("/copy");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("No replies")),
            "{:?}",
            app.notice.as_ref().map(|notice| &notice.message)
        );

        app.session.messages.push(Message::new(Role::User, "hi"));
        app.session
            .messages
            .push(Message::new(Role::Assistant, "first answer"));
        app.session
            .messages
            .push(Message::new(Role::Assistant, "second answer"));

        // Bare `/copy` is the newest reply; `n` counts back from it.
        assert!(matches!(
            app.command("/copy"),
            Action::CopyClipboard(ref text) if text == "second answer"
        ));
        assert!(matches!(
            app.command("/copy 2"),
            Action::CopyClipboard(ref text) if text == "first answer"
        ));
        // Past the first reply it says how many there are instead of copying.
        app.command("/copy 9");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("Only 2 replies")),
            "{:?}",
            app.notice.as_ref().map(|notice| &notice.message)
        );
        // A non-number is a usage error, not a crash.
        app.command("/copy later");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("Usage: /copy")),
            "{:?}",
            app.notice.as_ref().map(|notice| &notice.message)
        );
    }

    #[test]
    fn custom_commands_are_offered_after_the_builtins() {
        let root = crate::temp::unique_dir("yopes-palette-command");
        std::fs::create_dir_all(root.join(".yopes/commands")).unwrap();
        std::fs::write(
            root.join(".yopes/commands/ship.md"),
            "---\ndescription: Ship the app\n---\nShip it.",
        )
        .unwrap();
        let mut app = test_app();
        app.working_dir = root.clone();

        // `/sh` matches no builtin, so the custom command is the only row.
        app.input.set("/sh".to_owned());
        let rows = app.palette_matches();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].label, "/ship");
        assert_eq!(rows[0].description, "Ship the app");
        assert!(rows[0].submit, "a command row runs on enter");

        // An empty slash keeps every builtin and appends the custom one.
        app.input.set("/".to_owned());
        let labels: Vec<String> = app
            .palette_matches()
            .into_iter()
            .map(|row| row.label)
            .collect();
        let at = |label: &str| labels.iter().position(|row| row == label);
        assert_eq!(labels.first().map(String::as_str), Some("/help"));
        assert!(labels.contains(&"/set [key]".to_owned()), "{labels:?}");
        assert!(at("/ship").is_some(), "{labels:?}");
        assert!(
            at("/ship") > at("/help"),
            "the custom row comes after: {labels:?}"
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn mcp_reports_its_servers_instead_of_a_usage_error() {
        let mut app = test_app();
        app.command("/mcp");
        let notice = app.notice.as_ref().map(|notice| notice.message.clone());
        assert!(
            notice
                .as_deref()
                .is_some_and(|message| message.contains("MCP")),
            "{notice:?}"
        );
        app.command("/mcp sideways");
        assert!(
            app.notice
                .as_ref()
                .is_some_and(|notice| notice.message.contains("Usage: /mcp")),
            "{:?}",
            app.notice.as_ref().map(|notice| &notice.message)
        );
    }

    #[test]
    fn arguments_complete_once_the_command_name_is_typed() {
        use super::argument_suggestions;

        let labels = |value: &str| {
            argument_suggestions(value)
                .into_iter()
                .map(|suggestion| suggestion.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels("/set "),
            vec![
                "tools",
                "theme",
                "border",
                "motion",
                "weather",
                "websearch",
                "system",
                "compact",
                "effort",
                "discord",
                "image-endpoint",
                "chat-endpoint"
            ]
        );
        assert_eq!(labels("/set t"), vec!["tools", "theme"]);
        assert_eq!(labels("/set theme da"), vec!["dark"]);
        assert_eq!(
            labels("/provider "),
            vec!["connect", "disconnect", "models"]
        );
        assert_eq!(labels("/session n"), vec!["new", "next"]);
        // The completion keeps the words already typed.
        let dark = argument_suggestions("/set theme da")
            .into_iter()
            .next()
            .expect("suggestion");
        assert_eq!(dark.completion, "/set theme dark");
        assert!(!dark.submit, "an argument completion stays editable");
        // Free-text arguments, and a line past its known words, offer nothing.
        assert!(labels("/goal ").is_empty());
        assert!(labels("/set theme dark ").is_empty());
        assert!(labels("hello ").is_empty());
    }

    #[test]
    fn completion_adds_a_space_only_when_arguments_are_expected() {
        let session = COMMANDS
            .iter()
            .find(|command| command.name == "/session")
            .unwrap();
        assert_eq!(session.completion(), "/session ");
        let help = COMMANDS
            .iter()
            .find(|command| command.name == "/help")
            .unwrap();
        assert_eq!(help.completion(), "/help");
    }
}
