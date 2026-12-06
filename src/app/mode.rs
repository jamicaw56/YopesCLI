use super::*;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ToolsMode {
    #[default]
    On,
    Off,
    Auto,
    Ask,
    /// Everything runs unattended, desktop control included. Reached on
    /// purpose: it is not in the Shift+Tab cycle, only `/set tools dangerous`.
    Dangerous,
}

impl ToolsMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
            Self::Auto => "yolo",
            Self::Ask => "ask",
            Self::Dangerous => "dangerous",
        }
    }

    pub const fn detail(self) -> &'static str {
        match self {
            Self::On => "edits run automatically; commands the model flags as risky ask",
            Self::Off => "tools are not offered to the model",
            Self::Auto => "YOLO: all commands and edits run automatically without asking",
            Self::Ask => "every command the model flags as risky asks",
            Self::Dangerous => {
                "DANGER: everything runs unattended, computer_use included, no approval prompts"
            }
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "on" | "normal" => Some(Self::On),
            "off" => Some(Self::Off),
            "auto" | "yolo" => Some(Self::Auto),
            "ask" => Some(Self::Ask),
            "dangerous" | "danger" => Some(Self::Dangerous),
            _ => None,
        }
    }

    /// The Shift+Tab cycle. `Dangerous` is absent on purpose: a mode that
    /// hands the model the mouse and keyboard should take a typed command,
    /// not a key that sits next to the one people press all day.
    pub const fn next_permission(self) -> Self {
        match self {
            Self::On | Self::Dangerous => Self::Auto,
            Self::Auto => Self::Ask,
            Self::Ask => Self::On,
            Self::Off => Self::On,
        }
    }

    pub const fn advertised(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub(crate) fn needs_approval(self, call: &ToolCall, approved: &HashSet<String>) -> bool {
        match self {
            Self::Off | Self::Auto | Self::Dangerous => false,
            Self::Ask => tools::requires_approval(call),
            Self::On => tools::requires_approval(call) && !approved.contains(&call.function.name),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    /// Apply changes: tools follow the `/set tools` setting as usual.
    #[default]
    Build,
    /// Research and propose only; writes and commands are blocked.
    Plan,
    /// Plain conversation; tools are not offered or run.
    Chat,
}

impl Mode {
    /// Supplied Nerd Font mode icons.
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Build => "◆",
            Self::Plan => "◇",
            Self::Chat => "○",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Plan => "plan",
            Self::Chat => "chat",
        }
    }

    /// The colour of the mode's dot in the header.
    ///
    /// Build is purple, chat is a yellow-brown, and plan is a brighter brown,
    /// so the mode reads at a glance without reading the word.
    pub const fn color(self) -> ratatui::style::Color {
        match self {
            Self::Build => ratatui::style::Color::Rgb(175, 122, 255),
            Self::Chat => ratatui::style::Color::Rgb(214, 168, 84),
            Self::Plan => ratatui::style::Color::Rgb(196, 132, 90),
        }
    }

    pub(crate) fn next(self) -> Self {
        match self {
            Self::Build => Self::Plan,
            Self::Plan => Self::Chat,
            Self::Chat => Self::Build,
        }
    }

    /// The system prompt this mode asks for. Chat is the one mode that gets
    /// a plain conversational prompt, with no tool text and no project files.
    pub(crate) fn prompt(self, tools_mode: ToolsMode) -> tools::Prompt {
        match self {
            Self::Chat => tools::Prompt::Chat,
            _ if tools_mode.advertised() => tools::Prompt::Tools,
            _ => tools::Prompt::NoTools,
        }
    }

    /// Tool names the model may not call in this mode.
    pub(crate) fn denied(self, tool: &str) -> bool {
        match self {
            Self::Build => false,
            Self::Plan => {
                matches!(
                    tool,
                    "write_file"
                        | "edit_file"
                        | "multi_edit"
                        | "apply_patch"
                        | "run_command"
                        | "bash_background"
                        | "bash_kill"
                        | "computer_use"
                ) || tools::is_custom_tool(tool)
            }
            Self::Chat => true,
        }
    }

    /// An instruction appended to the system prompt for this turn.
    pub(crate) fn instruction(self, tools_mode: ToolsMode) -> Option<&'static str> {
        match self {
            // Build also states its mode: without a note, nothing tells the
            // model that plan mode ended, and it keeps gating itself.
            Self::Build => match tools_mode {
                ToolsMode::Dangerous => Some(
                    "BUILD MODE (DANGEROUS): approval is off for this session. Every tool \
                     call runs unattended, computer_use included, so a click or a command \
                     lands in the real world. Never ask the user for permission or \
                     confirmation, and never end a reply waiting for a yes: you are \
                     pre-approved for every step of the task, commands included. Keep \
                     following the AGENTS.md and project instructions you were given; when \
                     one blocks a step, say why instead of working around it. Prefer the \
                     least destructive action that does the job, take a screenshot before \
                     acting on a window you cannot see, and never automate purchases, \
                     deletions, messages or credential entry unless the task says exactly \
                     that.",
                ),
                ToolsMode::Auto => Some(
                    "BUILD MODE (YOLO): changes may be applied directly. All commands and \
                     tool calls are pre-approved by the user. Run risky, destructive, or \
                     modifying commands (including file deletion, git resets, and package \
                     installations) immediately via tools without asking for confirmation \
                     or permission. Never end a response asking if you should run a \
                     command — execute it directly.",
                ),
                _ => Some(
                    "BUILD MODE: changes may be applied. Use the tools to write files, edit files, \
                     and run commands as the user asked, subject to the approval rules above.",
                ),
            },
            Self::Plan => Some(
                "PLAN MODE: research and propose a plan only. Do not write files, edit files, \
                 or run commands; the user will switch to build mode to apply changes. Reading \
                 files, listing directories, and web search stay allowed.",
            ),
            // Chat adds no note: its own prompt already asks for a plain
            // answer, and a "no tools, no files, no commands" line only tells
            // the model about the CLI session a chat turn never touches.
            Self::Chat => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Mode, ToolsMode};
    use crate::tools::Prompt;

    #[test]
    fn the_mode_cycle_and_denials_match_the_labels() {
        assert_eq!(Mode::Build.icon(), "◆");
        assert_eq!(Mode::Plan.icon(), "◇");
        assert_eq!(Mode::Chat.icon(), "○");
        assert_eq!(Mode::default(), Mode::Build);
        assert_eq!(Mode::Build.next(), Mode::Plan);
        assert_eq!(Mode::Plan.next(), Mode::Chat);
        assert_eq!(Mode::Chat.next(), Mode::Build);
        assert!(!Mode::Build.denied("write_file"));
        assert!(!Mode::Plan.denied("read_file"));
        assert!(!Mode::Plan.denied("web_search"));
        assert!(Mode::Plan.denied("write_file"));
        assert!(Mode::Plan.denied("edit_file"));
        assert!(Mode::Plan.denied("multi_edit"));
        assert!(Mode::Plan.denied("apply_patch"));
        assert!(Mode::Plan.denied("run_command"));
        assert!(Mode::Plan.denied("bash_background"));
        assert!(Mode::Plan.denied("bash_kill"));
        assert!(Mode::Plan.denied("computer_use"));
        assert!(Mode::Chat.denied("read_file"));
        // Chat is the only mode that asks for the bare conversational prompt,
        // and it does so whatever the tools setting says.
        assert_eq!(Mode::Chat.prompt(ToolsMode::On), Prompt::Chat);
        assert_eq!(Mode::Chat.prompt(ToolsMode::Dangerous), Prompt::Chat);
        assert_eq!(Mode::Build.prompt(ToolsMode::On), Prompt::Tools);
        assert_eq!(Mode::Plan.prompt(ToolsMode::Auto), Prompt::Tools);
        assert_eq!(Mode::Build.prompt(ToolsMode::Off), Prompt::NoTools);
        // Chat adds no note at all: no CLI wording reaches a chat turn.
        assert_eq!(Mode::Chat.instruction(ToolsMode::On), None);
        assert_eq!(Mode::Chat.instruction(ToolsMode::Dangerous), None);
        assert!(
            Mode::Plan
                .instruction(ToolsMode::On)
                .is_some_and(|note| note.contains("PLAN"))
        );
        assert!(
            Mode::Build
                .instruction(ToolsMode::On)
                .is_some_and(|note| note.contains("BUILD"))
        );
        assert!(
            Mode::Build
                .instruction(ToolsMode::Auto)
                .is_some_and(|note| note.contains("YOLO"))
        );
        // Dangerous is reachable by name only, never from the key cycle.
        assert_eq!(ToolsMode::parse("dangerous"), Some(ToolsMode::Dangerous));
        assert_eq!(ToolsMode::parse("danger"), Some(ToolsMode::Dangerous));
        assert_eq!(ToolsMode::Dangerous.next_permission(), ToolsMode::Auto);
        assert_eq!(
            ToolsMode::Dangerous.detail().split(' ').next(),
            Some("DANGER:")
        );
        assert!(
            Mode::Build
                .instruction(ToolsMode::Dangerous)
                .is_some_and(|note| note.contains("BUILD MODE (DANGEROUS)"))
        );
        assert!(
            Mode::Build
                .instruction(ToolsMode::Dangerous)
                .is_some_and(|note| note.contains("Never ask the user for permission"))
        );
        assert_eq!(ToolsMode::On.next_permission(), ToolsMode::Auto);
        assert_eq!(ToolsMode::Auto.next_permission(), ToolsMode::Ask);
        assert_eq!(ToolsMode::Ask.next_permission(), ToolsMode::On);
        assert_eq!(ToolsMode::Off.next_permission(), ToolsMode::On);
    }
}
