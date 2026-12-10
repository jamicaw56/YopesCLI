//! The `/skills add` form: one box per field, arrows and tab to move between
//! them, and Save writes `.yopes/skills/<name>/SKILL.md` in the workspace.
//!
//! Same shape as the add-provider form, so the two forms are learned once.

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SkillField {
    Name,
    Description,
    Body,
    Save,
}

impl SkillField {
    fn next(self) -> Self {
        match self {
            Self::Name => Self::Description,
            Self::Description => Self::Body,
            Self::Body => Self::Save,
            Self::Save => Self::Name,
        }
    }

    fn previous(self) -> Self {
        match self {
            Self::Name => Self::Save,
            Self::Description => Self::Name,
            Self::Body => Self::Description,
            Self::Save => Self::Body,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Name => "Skill name",
            Self::Description => "Description (when the model should use it)",
            Self::Body => "Instructions",
            Self::Save => "Save",
        }
    }
}

#[derive(Default)]
pub struct SkillForm {
    pub field: SkillField,
    pub name: String,
    pub description: String,
    pub body: String,
    pub error: Option<String>,
}

impl Default for SkillField {
    fn default() -> Self {
        Self::Name
    }
}

impl SkillForm {
    fn value_mut(&mut self) -> Option<&mut String> {
        match self.field {
            SkillField::Name => Some(&mut self.name),
            SkillField::Description => Some(&mut self.description),
            SkillField::Body => Some(&mut self.body),
            SkillField::Save => None,
        }
    }
}

impl App {
    /// `/skills add`: the empty form, focused on the name.
    pub(crate) fn open_skill_form(&mut self) {
        self.skill_form = Some(SkillForm::default());
    }

    pub(crate) fn skill_form_open(&self) -> bool {
        self.skill_form.is_some()
    }

    pub(crate) fn handle_skill_form_key(&mut self, key: KeyEvent) -> Action {
        if self.skill_form.is_none() {
            return Action::None;
        }
        let mut save = false;
        {
            let form = self.skill_form.as_mut().expect("checked above");
            match key.code {
                KeyCode::Esc => self.skill_form = None,
                KeyCode::Tab | KeyCode::Down => form.field = form.field.next(),
                KeyCode::BackTab | KeyCode::Up => form.field = form.field.previous(),
                KeyCode::Enter if form.field == SkillField::Save => save = true,
                // The instructions are several lines, so enter breaks the line
                // there; every other box moves on.
                KeyCode::Enter if form.field == SkillField::Body => form.body.push('\n'),
                KeyCode::Enter => form.field = form.field.next(),
                KeyCode::Backspace => {
                    if let Some(value) = form.value_mut() {
                        value.pop();
                        form.error = None;
                    }
                }
                KeyCode::Char(character)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    if let Some(value) = form.value_mut() {
                        value.push(character);
                        form.error = None;
                    }
                }
                _ => {}
            }
        }
        if save {
            return self.save_skill_form();
        }
        Action::None
    }

    /// Write the form as a skill file. The name is the directory and the
    /// slash command, so an existing one is refused instead of overwritten.
    pub(crate) fn save_skill_form(&mut self) -> Action {
        let Some(form) = self.skill_form.as_ref() else {
            return Action::None;
        };
        let name = form.name.trim().to_owned();
        let description = form.description.trim().replace('\n', " ");
        let body = form.body.clone();
        let fail = |app: &mut Self, message: String| {
            if let Some(form) = app.skill_form.as_mut() {
                form.error = Some(message);
            }
            Action::None
        };
        if !skills::valid_name(&name) {
            return fail(
                self,
                "Name: letters, digits, `-` and `_` only, no spaces".to_owned(),
            );
        }
        if description.is_empty() {
            return fail(
                self,
                "A description tells the model when to use it".to_owned(),
            );
        }
        let dir = self.working_dir().join(".yopes").join("skills").join(&name);
        let file = dir.join("SKILL.md");
        if file.exists() {
            return fail(self, format!("A skill named /{name} already exists"));
        }
        let text = format!(
            "---\nname: {name}\ndescription: {description}\n---\n\n{}\n",
            body.trim()
        );
        if let Err(error) = fs::create_dir_all(&dir).and_then(|()| fs::write(&file, text)) {
            return fail(self, format!("Could not write {name}: {error}"));
        }
        self.skill_form = None;
        self.info(format!(
            "Saved skill /{name} — /{name} runs it, or ask for it in words"
        ));
        Action::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn type_text(app: &mut App, text: &str) {
        for character in text.chars() {
            app.handle_skill_form_key(key(KeyCode::Char(character)));
        }
    }

    #[test]
    fn the_form_saves_a_skill_that_the_palette_then_finds() {
        let root = crate::temp::unique_dir("yopes-skill-form");
        let mut app = crate::app::test_app();
        app.working_dir = root.clone();
        app.open_skill_form();
        type_text(&mut app, "deploy");
        app.handle_skill_form_key(key(KeyCode::Tab));
        type_text(&mut app, "Deploy the app");
        app.handle_skill_form_key(key(KeyCode::Tab));
        type_text(&mut app, "Run ship.sh");
        app.handle_skill_form_key(key(KeyCode::Enter)); // newline in the body
        type_text(&mut app, "Then verify.");
        // Four tabs from the body: save
        app.handle_skill_form_key(key(KeyCode::Tab));
        assert_eq!(app.skill_form.as_ref().unwrap().field, SkillField::Save);
        app.handle_skill_form_key(key(KeyCode::Enter));

        let saved = root.join(".yopes/skills/deploy/SKILL.md");
        let text = fs::read_to_string(&saved).unwrap();
        assert!(text.contains("name: deploy"), "{text}");
        assert!(text.contains("description: Deploy the app"), "{text}");
        assert!(text.contains("Run ship.sh\nThen verify."), "{text}");
        assert!(app.skill_form.is_none());
        assert!(
            crate::skills::palette(&root)
                .iter()
                .any(|(name, _)| name == "deploy"),
            "the saved skill is discovered"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_bad_name_or_a_taken_one_is_refused_and_the_form_stays() {
        let root = crate::temp::unique_dir("yopes-skill-form-refuse");
        let mut app = crate::app::test_app();
        app.working_dir = root.clone();
        app.open_skill_form();
        app.handle_skill_form_key(key(KeyCode::Tab));
        type_text(&mut app, "no description");
        app.skill_form.as_mut().unwrap().field = SkillField::Save;
        app.handle_skill_form_key(key(KeyCode::Enter));
        assert!(app.skill_form.as_ref().unwrap().error.is_some());
        assert!(!root.join(".yopes").exists() || !root.join(".yopes/skills").exists());

        fs::create_dir_all(root.join(".yopes/skills/taken")).unwrap();
        fs::write(
            root.join(".yopes/skills/taken/SKILL.md"),
            "---\nname: taken\ndescription: x\n---\nbody",
        )
        .unwrap();
        let form = app.skill_form.as_mut().unwrap();
        form.name = "taken".to_owned();
        form.description = "again".to_owned();
        form.error = None;
        form.field = SkillField::Save;
        app.handle_skill_form_key(key(KeyCode::Enter));
        assert!(
            app.skill_form
                .as_ref()
                .unwrap()
                .error
                .as_deref()
                .is_some_and(|error| error.contains("already exists"))
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn esc_closes_without_writing() {
        let root = crate::temp::unique_dir("yopes-skill-form-esc");
        let mut app = crate::app::test_app();
        app.working_dir = root.clone();
        app.open_skill_form();
        type_text(&mut app, "abandoned");
        app.handle_skill_form_key(key(KeyCode::Esc));
        assert!(app.skill_form.is_none());
        assert!(!root.join(".yopes").exists());
        let _ = fs::remove_dir_all(root);
    }
}
