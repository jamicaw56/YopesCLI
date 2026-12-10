//! Per-session git worktrees behind `--isolate`.
//!
//! A session there edits a checkout of its own on a branch of its own, so a
//! branch switch, a commit or a stray edit in one tab can never reach another
//! tab's working tree. The checkout path and branch are recorded in the
//! session file, so a resume returns to the same tree instead of the main
//! clone.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Result, bail};

use crate::session::Session;

/// The repository root of `dir`, or `None` when `dir` is not inside a git
/// worktree. A missing `git` counts as not a repository.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let root = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!root.is_empty()).then(|| PathBuf::from(root))
}

/// The branch an isolated session works on.
pub fn branch_name(session_id: u64) -> String {
    format!("yopes/session-{session_id}")
}

/// Give `session` its own worktree and branch, and return the checkout
/// directory. The session's own checkout is reused, so calling this again for
/// the same session (a resume, or a second `--isolate`) changes nothing.
pub fn isolate(repo: &Path, session: &mut Session) -> Result<PathBuf> {
    isolate_in(
        &crate::config::yopes_home().join("worktrees"),
        repo,
        session,
    )
}

/// The checkout a resumed session recorded, when it still exists on disk.
/// `None` means the session works in whatever directory it started in.
pub fn recorded(session: &Session) -> Option<PathBuf> {
    session.worktree.clone().filter(|dir| dir.is_dir())
}

/// `isolate` with the base directory named, so a test writes its checkouts
/// into a temp directory instead of the user's `~/.yopes`.
pub fn isolate_in(base: &Path, repo: &Path, session: &mut Session) -> Result<PathBuf> {
    if let Some(existing) = session.worktree.clone()
        && existing.is_dir()
    {
        return Ok(existing);
    }
    let branch = branch_name(session.id);
    let dir = base
        .join(slug(repo))
        .join(format!("session-{}", session.id));
    if !dir.is_dir() {
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // A fresh branch first: a session id never repeats, so that is the
        // normal case. The fallback covers a checkout deleted by hand while
        // the branch still holds the session's commits.
        if !worktree_add(repo, &dir, &branch, true) && !worktree_add(repo, &dir, &branch, false) {
            bail!("git worktree add failed for {branch} in {}", repo.display());
        }
    }
    session.worktree = Some(dir.clone());
    session.branch = Some(branch);
    Ok(dir)
}

/// One `git worktree add`: `create` makes the branch from `HEAD`, otherwise
/// the named branch is checked out.
fn worktree_add(repo: &Path, dir: &Path, branch: &str, create: bool) -> bool {
    let mut command = Command::new("git");
    command.arg("-C").arg(repo).arg("worktree").arg("add");
    if create {
        command.arg("-b").arg(branch).arg(dir);
    } else {
        command.arg(dir).arg(branch);
    }
    command.output().is_ok_and(|output| output.status.success())
}

/// A folder name that tells one repository from another: the folder name plus
/// a hash of the full path, so two `web/` repositories keep separate roots.
fn slug(repo: &Path) -> String {
    let name: String = repo
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("repo")
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            }
        })
        .collect();
    // Lowercased: Windows and macOS treat `Repo` and `repo` as one directory.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in repo.to_string_lossy().to_lowercase().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    format!("{name}-{hash:016x}")
}

#[cfg(test)]
mod tests {
    use std::{path::Path, process::Command};

    use super::{branch_name, isolate_in};

    fn git(dir: &Path, args: &[&str]) -> bool {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .is_ok_and(|output| output.status.success())
    }

    /// A repository with one commit, or `None` when git is not installed.
    fn repo() -> Option<std::path::PathBuf> {
        if !git(Path::new("."), &["--version"]) {
            return None;
        }
        let path = crate::temp::unique_dir("worktree-repo").join("project");
        std::fs::create_dir_all(&path).unwrap();
        assert!(git(&path, &["init"]));
        git(&path, &["config", "user.email", "test@example.com"]);
        git(&path, &["config", "user.name", "Test"]);
        std::fs::write(path.join("a.txt"), "one\n").unwrap();
        assert!(git(&path, &["add", "a.txt"]));
        assert!(git(&path, &["commit", "-m", "first"]));
        Some(path)
    }

    fn head(dir: &Path) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    #[test]
    fn each_session_gets_its_own_checkout_and_branch() {
        let Some(repo) = repo() else { return };
        let base = crate::temp::unique_dir("worktree-base");
        let mut first = crate::session::Session::new();
        let mut second = crate::session::Session::new();

        let first_dir = isolate_in(&base, &repo, &mut first).unwrap();
        let second_dir = isolate_in(&base, &repo, &mut second).unwrap();

        assert_ne!(first_dir, second_dir);
        // The checkout carries the repository's content at its own HEAD.
        assert!(first_dir.join("a.txt").is_file());
        assert_eq!(first.branch, Some(branch_name(first.id)));
        assert_eq!(head(&first_dir), branch_name(first.id));
        assert_eq!(head(&second_dir), branch_name(second.id));
        // The main clone never leaves its own branch.
        assert_ne!(head(&repo), branch_name(first.id));
        // Reusing the session reuses its checkout.
        assert_eq!(isolate_in(&base, &repo, &mut first).unwrap(), first_dir);
    }

    #[test]
    fn an_edit_in_one_checkout_never_reaches_another() {
        let Some(repo) = repo() else { return };
        let base = crate::temp::unique_dir("worktree-edit");
        let mut first = crate::session::Session::new();
        let mut second = crate::session::Session::new();
        let first_dir = isolate_in(&base, &repo, &mut first).unwrap();
        let second_dir = isolate_in(&base, &repo, &mut second).unwrap();

        std::fs::write(first_dir.join("a.txt"), "edited\n").unwrap();

        assert_eq!(
            std::fs::read_to_string(second_dir.join("a.txt"))
                .unwrap()
                .trim(),
            "one"
        );
        assert_eq!(
            std::fs::read_to_string(repo.join("a.txt")).unwrap().trim(),
            "one"
        );
    }

    #[test]
    fn a_plain_directory_is_not_a_repository() {
        let dir = crate::temp::unique_dir("worktree-plain");
        assert_eq!(super::repo_root(&dir), None);
    }

    #[test]
    fn a_resumed_session_returns_to_its_recorded_checkout() {
        let mut session = crate::session::Session::new();
        assert_eq!(super::recorded(&session), None);
        let dir = crate::temp::unique_dir("worktree-recorded");
        session.worktree = Some(dir.clone());
        assert_eq!(super::recorded(&session), Some(dir.clone()));
        // A checkout deleted from under it is not a place to land.
        session.worktree = Some(dir.join("gone"));
        assert_eq!(super::recorded(&session), None);
    }
}
