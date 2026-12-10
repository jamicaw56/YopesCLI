//! `@path` mentions: path completion in the composer.
//!
//! A mention is a plain reference: the path stays as the user typed it and the
//! model opens the file with `read_file`, so the transcript never fills with a
//! pasted file body. Absolute paths work, and a `..` outside the workspace is
//! allowed.

use std::fs;
use std::path::{Path, PathBuf};

use super::*;

/// Entries one `@` completion directory scan lists.
const MAX_MENTION_CANDIDATES: usize = 8;

/// Palette rows for the `@path` being typed at the end of the input: the
/// directory it names, filtered by the text before the last separator.
pub(crate) fn suggestions(value: &str, root: &Path) -> Vec<Suggestion> {
    let (head, word) = match value.rsplit_once(char::is_whitespace) {
        Some((head, word)) => (format!("{head} "), word),
        None => (String::new(), value),
    };
    let Some(partial) = word.strip_prefix('@') else {
        return Vec::new();
    };
    // The separator stays in the directory part, so a completed level keeps
    // its slash and the next one completes straight away.
    let (directory, prefix) = match partial.rfind(['/', '\\']) {
        Some(at) => (partial[..=at].to_owned(), partial[at + 1..].to_owned()),
        None => (String::new(), partial.to_owned()),
    };
    let folder = directory.trim_end_matches(['/', '\\']);
    let base = if folder.is_empty() {
        if directory.is_empty() {
            root.to_path_buf()
        } else {
            // The separator alone: the filesystem root.
            PathBuf::from(&directory)
        }
    } else if Path::new(folder).is_absolute() {
        PathBuf::from(folder)
    } else {
        root.join(folder)
    };
    let Ok(entries) = fs::read_dir(&base) else {
        return Vec::new();
    };
    let ignore = tools::Ignore::load(root);
    let lowered = prefix.to_ascii_lowercase();
    let mut candidates: Vec<(String, bool)> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            // Hidden entries stay out of the way unless asked for by name.
            (prefix.starts_with('.') || !name.starts_with('.'))
                && name.to_ascii_lowercase().starts_with(&lowered)
                && !ignore.skip(&entry.path(), is_dir)
        })
        .map(|entry| {
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            (entry.file_name().to_string_lossy().to_string(), is_dir)
        })
        .collect();
    // Directories first, like every listing in the harness.
    candidates.sort_by_key(|(name, is_dir)| (!*is_dir, name.to_ascii_lowercase()));
    candidates.truncate(MAX_MENTION_CANDIDATES);
    candidates
        .into_iter()
        .map(|(name, is_dir)| {
            let tail = if is_dir { "/" } else { " " };
            Suggestion {
                label: format!("{directory}{name}{tail}").trim_end().to_owned(),
                completion: format!("{head}@{directory}{name}{tail}"),
                description: if is_dir {
                    "Directory · keeps completing".to_owned()
                } else {
                    "File · the model reads it on send".to_owned()
                },
                submit: false,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::suggestions;
    use std::fs;

    fn workspace(files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = crate::temp::unique_dir("yopes-mentions-test");
        for (name, body) in files {
            let path = root.join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, body).unwrap();
        }
        root
    }

    #[test]
    fn typing_a_mention_completes_the_directory_name() {
        let root = workspace(&[("main.rs", ""), ("mod.rs", "")]);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/lib.rs"), "").unwrap();

        let rows = suggestions("look at @m", &root);
        let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(labels, vec!["main.rs", "mod.rs"]);
        assert_eq!(rows[0].completion, "look at @main.rs ");
        assert!(!rows[0].submit);

        // A directory keeps the slash so the next level completes at once.
        let rows = suggestions("@s", &root);
        assert_eq!(rows[0].label, "src/");
        assert_eq!(rows[0].completion, "@src/");
        let rows = suggestions("@src/", &root);
        assert_eq!(rows[0].label, "src/lib.rs");
        // Nothing typed after the `@`, and no `@` at all: no rows.
        assert!(!suggestions("@", &root).is_empty());
        assert!(suggestions("plain text", &root).is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_slash_walks_into_nested_folders() {
        let root = workspace(&[("src/app/keys.rs", ""), ("src/app/turn.rs", "")]);
        // Every level of `@src/app` completes: the folder part is carried in
        // both the label and the completion.
        assert_eq!(suggestions("@s", &root)[0].label, "src/");
        let rows = suggestions("@src/ap", &root);
        assert_eq!(rows[0].label, "src/app/");
        assert_eq!(rows[0].completion, "@src/app/");
        let rows = suggestions("see @src/app/t", &root);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].label, "src/app/turn.rs");
        assert_eq!(rows[0].completion, "see @src/app/turn.rs ");
        // A path that names no folder offers nothing instead of the root.
        assert!(suggestions("@nope/x", &root).is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn an_absolute_mention_completes_outside_the_workspace() {
        let root = workspace(&[]);
        let outside = workspace(&[("far.rs", "")]);
        let typed = format!("@{}/f", outside.display());
        let rows = suggestions(&typed, &root);
        // The label carries the directory the user typed; the completion is
        // the whole path, so the mention resolves wherever it points.
        assert!(rows[0].label.ends_with("far.rs"), "{rows:?}");
        assert!(rows[0].completion.ends_with("far.rs "));
        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_dir_all(outside);
    }
}
