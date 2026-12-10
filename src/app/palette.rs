use super::*;

impl App {
    /// The palette rows: command names while the name is being typed, then
    /// the command's arguments, so neither has to be memorised.
    pub(crate) fn palette_matches(&self) -> Vec<Suggestion> {
        if self.palette_hidden {
            return Vec::new();
        }
        let commands: Vec<_> = matching_commands(&self.input.value)
            .into_iter()
            // /music stays out of the palette until it is turned on.
            .filter(|command| command.name != "/music" || self.music_enabled)
            .collect();
        if commands.is_empty() {
            // No builtin takes this name: a custom command might.
            let custom = custom_command_rows(&self.input.value, &self.working_dir);
            if !custom.is_empty() {
                return custom;
            }
        } else {
            let mut rows: Vec<Suggestion> = commands
                .into_iter()
                .map(|command| Suggestion {
                    label: command.display_name(),
                    completion: command.completion(),
                    description: command.description.to_owned(),
                    submit: true,
                })
                .collect();
            // Custom commands from `.yopes/commands/` come after the builtins,
            // so a user file never hides `/help`.
            rows.extend(custom_command_rows(&self.input.value, &self.working_dir));
            return rows;
        }
        let arguments = argument_suggestions(&self.input.value);
        if !arguments.is_empty() {
            return arguments;
        }
        // No command takes this word: a `@path` completes from the workspace.
        let root = self.working_dir.clone();
        mentions::suggestions(&self.input.value, &root)
    }

    pub(crate) fn palette_selected(&self) -> usize {
        let count = self.palette_matches().len();
        if count == 0 {
            0
        } else {
            self.palette_index.min(count - 1)
        }
    }

    pub(crate) fn palette_open(&self) -> bool {
        !self.palette_matches().is_empty()
    }

    pub(crate) fn reset_palette(&mut self) {
        self.palette_index = 0;
        self.palette_hidden = false;
    }

    pub(crate) fn palette_move(&mut self, forward: bool) {
        let count = self.palette_matches().len();
        if count == 0 {
            return;
        }
        let current = self.palette_index.min(count - 1);
        self.palette_index = if forward {
            (current + 1) % count
        } else {
            (current + count - 1) % count
        };
    }

    /// Complete the selected row into the composer, keeping the palette closed
    /// until the next keystroke reopens it.
    pub(crate) fn palette_complete(&mut self) -> Option<Suggestion> {
        let matches = self.palette_matches();
        let index = self.palette_index.min(matches.len().saturating_sub(1));
        let suggestion = matches.get(index).cloned()?;
        self.input.set(suggestion.completion.clone());
        self.palette_index = 0;
        // A folder keeps the palette up so the level inside it completes next;
        // a file or a command closes it until the next keystroke.
        self.palette_hidden = !suggestion.completion.ends_with('/');
        Some(suggestion)
    }

    /// Enter on the palette: a completed command runs, a completed argument
    /// stays in the composer for the rest of the line.
    pub(crate) fn palette_accept(&mut self) -> Action {
        match self.palette_complete() {
            Some(suggestion) if suggestion.submit => self.submit(),
            _ => Action::None,
        }
    }
}

/// Palette rows for custom slash commands: any skill or `.yopes/commands/`
/// file whose name starts with what was typed after the slash. Builtins are
/// matched first, so a user file never shadows one.
fn custom_command_rows(value: &str, root: &std::path::Path) -> Vec<Suggestion> {
    let Some(query) = value.strip_prefix('/') else {
        return Vec::new();
    };
    if query.contains(' ') {
        return Vec::new();
    }
    let query = query.to_ascii_lowercase();
    skills::palette(root)
        .into_iter()
        // A file cannot shadow a builtin: that name already runs something.
        .filter(|(name, _)| {
            !COMMANDS
                .iter()
                .any(|command| command.name[1..].eq_ignore_ascii_case(name))
        })
        .filter(|(name, _)| name.to_ascii_lowercase().starts_with(&query))
        .map(|(name, description)| Suggestion {
            label: format!("/{name}"),
            completion: format!("/{name} "),
            description,
            submit: true,
        })
        .collect()
}
