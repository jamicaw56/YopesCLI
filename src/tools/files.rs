use std::{
    collections::{HashMap, VecDeque},
    fs,
};

use super::preview::{edit_file_preview, preview_error, write_file_preview};
use super::*;

#[derive(Deserialize)]
struct ListDirArgs {
    #[serde(default)]
    path: Option<String>,
}

pub(super) fn list_dir(arguments: &str) -> Result<String> {
    let args: ListDirArgs = parse(arguments)?;
    let requested = args.path.as_deref().unwrap_or(".").trim();
    let requested = if requested.is_empty() { "." } else { requested };
    directory_listing(requested)
}

/// The listing shared by `list_dir` and `read_file` on a directory: reading
/// `.` is the fastest way to see the workspace layout.
fn directory_listing(requested: &str) -> Result<String> {
    let directory = resolve(requested);
    if !directory.is_dir() {
        bail!("{requested} is not a directory");
    }
    let ignore = Ignore::load(&workspace());
    let mut entries = fs::read_dir(&directory)
        .with_context(|| format!("listing {requested}"))?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
            !ignore.skip(&entry.path(), is_dir)
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| {
        let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        (!is_dir, name)
    });

    let mut lines = Vec::new();
    for entry in entries.iter().take(MAX_LIST_ENTRIES) {
        let name = entry.file_name().to_string_lossy().to_string();
        let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
        if is_dir {
            lines.push(format!("{name}/"));
        } else {
            let size = entry.metadata().map_or(0, |meta| meta.len());
            lines.push(format!("{name}  {size} B"));
        }
    }
    if entries.len() > MAX_LIST_ENTRIES {
        lines.push(format!(
            "… {} more entries",
            entries.len() - MAX_LIST_ENTRIES
        ));
    }
    if lines.is_empty() {
        lines.push("(empty)".to_owned());
    }
    Ok(truncate_output(format!(
        "{requested}/\n{}\n",
        lines.join("\n")
    )))
}

#[derive(Deserialize)]
struct ReadImageArgs {
    path: String,
}

/// Switch the workspace the tools resolve relative paths against. The path
/// is normalized (`..` collapsed) and must exist; moving outside the
/// workspace or the temp root asks the user first. The caller applies the
/// result to its own working directory — the session for the tab, the loop
/// for a subagent — so the process working directory never changes and every
/// tab keeps its own.
pub(super) fn move_to(arguments: &str) -> Result<String> {
    let args: ReadImageArgs = parse(arguments)?;
    let requested = args.path.trim();
    if requested.is_empty() {
        bail!("path cannot be empty");
    }
    let target = normalize_target(&resolve(requested));
    if !target.is_dir() {
        bail!("{} is not a directory", requested);
    }
    Ok(format!("Working directory: {}.", target.display()))
}

/// The absolute target of a `move_to` call, resolved against `workspace`:
/// the caller updates its own working directory with it when the call ran.
pub fn move_target(call: &ToolCall, workspace: &Path) -> Option<PathBuf> {
    let args: ReadImageArgs = parse(&call.function.arguments).ok()?;
    let requested = args.path.trim();
    if requested.is_empty() {
        return None;
    }
    Some(scoped_workspace(workspace, || {
        normalize_target(&resolve(requested))
    }))
}

/// Collapse `.` and `..` components of an already-resolved path without
/// touching the filesystem, so a move target reads as the real location.
fn normalize_target(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Validate an image and report it; the app reads the pixels itself and sends
/// them as a real image part, which a text tool result cannot carry.
pub(super) fn read_image(arguments: &str) -> Result<String> {
    let args: ReadImageArgs = parse(arguments)?;
    let path = resolve(&args.path);
    let metadata = fs::metadata(&path).with_context(|| format!("reading {}", args.path))?;
    if !metadata.is_file() {
        bail!("{} is not a file", args.path);
    }
    if metadata.len() > MAX_READ_IMAGE_BYTES {
        bail!(
            "{} is too large ({} bytes; the limit is {MAX_READ_IMAGE_BYTES})",
            args.path,
            metadata.len()
        );
    }
    let (width, height) = image::image_dimensions(&path)
        .with_context(|| format!("{} is not a PNG or JPEG image", args.path))?;
    Ok(format!(
        "{} ({width}x{height}) — the image is attached to this result.",
        args.path
    ))
}

#[derive(Deserialize)]
struct ReadFileArgs {
    path: String,
    #[serde(default)]
    start_line: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
}
pub(super) fn read_file(arguments: &str) -> Result<String> {
    let args: ReadFileArgs = parse(arguments)?;
    let path = resolve(&args.path);
    let metadata = fs::metadata(&path).with_context(|| format!("reading {}", args.path))?;
    if metadata.is_dir() {
        if args.start_line.is_some() || args.limit.is_some() {
            bail!(
                "{} is a directory; line ranges only apply to files",
                args.path
            );
        }
        let requested = args.path.trim();
        return directory_listing(if requested.is_empty() { "." } else { requested });
    }
    read_regular_file(&args.path, args.start_line, args.limit)
}

/// One regular file, optionally ranged; shared by `read_file` and `multi_read`.
fn read_regular_file(
    path: &str,
    start_line: Option<usize>,
    limit: Option<usize>,
) -> Result<String> {
    let resolved = resolve(path);
    let metadata = fs::metadata(&resolved).with_context(|| format!("reading {path}"))?;
    if !metadata.is_file() {
        bail!("{path} is not a file");
    }
    if metadata.len() > MAX_READ_BYTES {
        bail!(
            "{path} is too large ({} bytes; the limit is {MAX_READ_BYTES})",
            metadata.len()
        );
    }
    let source = fs::read_to_string(&resolved).with_context(|| format!("reading {path}"))?;
    let lines = source.lines().collect::<Vec<_>>();
    let total = lines.len();
    let start = start_line.unwrap_or(1).max(1);
    let limit = limit
        .unwrap_or(MAX_READ_LINES)
        .clamp(1, MAX_READ_LINE_LIMIT);
    if start > total && total > 0 {
        bail!("start_line {start} is past the end of {path} ({total} lines)");
    }
    let end = start.saturating_sub(1).saturating_add(limit).min(total);
    let mut output = format!("{path} ({total} lines)\n");
    if start > 1 || end < total {
        output.push_str(&format!("lines {start}-{end} of {total}\n"));
    }
    for line in &lines[start.saturating_sub(1)..end] {
        output.push_str(line);
        output.push('\n');
    }
    Ok(truncate_output(output))
}

#[derive(Deserialize)]
struct MultiReadArgs {
    paths: Vec<String>,
    #[serde(default)]
    all: bool,
}

pub(super) fn multi_read(arguments: &str) -> Result<String> {
    let args: MultiReadArgs = parse(arguments)?;
    if args.paths.is_empty() {
        bail!("paths cannot be empty");
    }
    let mut output = String::new();
    // Enforce the output cap while accumulating so a large directory does
    // not allocate a result proportional to its file count.
    let mut budget = MAX_OUTPUT_CHARS;
    let mut stopped = false;
    for requested in &args.paths {
        if !args.all {
            match read_regular_file(requested, None, None) {
                Ok(content) => {
                    push_bounded(&mut output, &mut budget, &content);
                    if budget == 0 {
                        stopped = true;
                        break;
                    }
                }
                Err(error) => output.push_str(&format!("{requested}: {error}\n")),
            }
            continue;
        }
        let names = match fs::read_dir(resolve(requested)) {
            Ok(entries) => {
                let ignore = Ignore::load(&workspace());
                let mut names = entries
                    .filter_map(|entry| entry.ok())
                    .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                    .filter(|entry| !ignore.skip(&entry.path(), false))
                    .map(|entry| entry.file_name().to_string_lossy().to_string())
                    .collect::<Vec<_>>();
                names.sort_by_key(|name| name.to_ascii_lowercase());
                names
            }
            Err(error) => {
                output.push_str(&format!("{requested}: {error}\n"));
                continue;
            }
        };
        if names.is_empty() {
            output.push_str(&format!("{requested}: (no files)\n"));
            continue;
        }
        for name in names {
            let display = format!("{requested}/{name}");
            match read_regular_file(&display, None, None) {
                Ok(content) => {
                    push_bounded(&mut output, &mut budget, &content);
                    if budget == 0 {
                        stopped = true;
                        break;
                    }
                }
                Err(error) => output.push_str(&format!("{display}: {error}\n")),
            }
        }
        if stopped {
            break;
        }
    }
    if stopped {
        output.push_str("\n… output truncated");
    }
    Ok(truncate_output(output))
}

#[derive(Deserialize)]
struct ReadAllArgs {
    #[serde(default)]
    path: Option<String>,
}

/// Read every text file under a directory, recursively, in path order.
/// `.yopesignore` applies; symlinks are not followed; non-UTF-8 and oversized
/// files are reported instead of read. Output uses the shared tool cap.
pub(super) fn read_all(arguments: &str) -> Result<String> {
    let args: ReadAllArgs = parse(arguments)?;
    let requested = args.path.as_deref().unwrap_or(".").trim();
    let requested = if requested.is_empty() { "." } else { requested };
    let directory = resolve(requested);
    if !directory.is_dir() {
        bail!("{requested} is not a directory");
    }
    let ignore = Ignore::load(&workspace());
    let mut queue = VecDeque::from([directory.clone()]);
    let mut paths = Vec::new();
    while let Some(directory) = queue.pop_front() {
        // Esc stops a walk over a large tree at the next directory.
        check_interrupt()?;
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(_) => continue,
            };
            if ignore.skip(&path, kind.is_dir()) {
                continue;
            }
            if kind.is_dir() {
                queue.push_back(path);
            } else if kind.is_file() {
                paths.push(path);
            }
        }
    }
    paths.sort();
    if paths.is_empty() {
        return Ok(format!("{requested}/ has no files"));
    }

    let mut output = String::new();
    let mut budget = MAX_OUTPUT_CHARS;
    for path in paths {
        // One check per file: the read that follows may hit a slow disk.
        check_interrupt()?;
        let relative = path.strip_prefix(&directory).unwrap_or(&path);
        let prefix = requested.trim_end_matches(|c| c == '/' || c == '\\');
        let display = format!("{prefix}/{}", relative.display());
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => {
                push_bounded(
                    &mut output,
                    &mut budget,
                    &format!("--- {display} ---\n{error}\n"),
                );
                continue;
            }
        };
        let content = if metadata.len() > MAX_READ_BYTES {
            format!(
                "[too large: {} bytes; limit {MAX_READ_BYTES}]\n",
                metadata.len()
            )
        } else {
            match fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) => format!("[not UTF-8 text: {error}]\n"),
            }
        };
        let lines = content.lines().count();
        push_bounded(
            &mut output,
            &mut budget,
            &format!("--- {display} ({lines} lines) ---\n"),
        );
        push_bounded(&mut output, &mut budget, &content);
        if !content.ends_with('\n') {
            push_bounded(&mut output, &mut budget, "\n");
        }
        if budget == 0 {
            break;
        }
    }
    Ok(truncate_output(output))
}

/// Append up to the remaining output budget; a full budget drops the text.
fn push_bounded(output: &mut String, budget: &mut usize, text: &str) {
    if *budget == 0 {
        return;
    }
    let taken: String = text.chars().take(*budget).collect();
    *budget -= taken.chars().count();
    output.push_str(&taken);
}

#[derive(Deserialize)]
pub(super) struct WriteFileArgs {
    pub(super) path: String,
    pub(super) content: String,
}

pub(super) fn write_file(arguments: &str) -> Result<String> {
    let args: WriteFileArgs = parse(arguments)?;
    if args.content.len() > MAX_WRITE_BYTES {
        bail!(
            "content is too large ({} bytes; the limit is {MAX_WRITE_BYTES})",
            args.content.len()
        );
    }
    let path = resolve(&args.path);
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    fs::write(&path, args.content.as_bytes()).with_context(|| format!("writing {}", args.path))?;
    Ok(format!(
        "Wrote {} bytes to {}.",
        args.content.len(),
        args.path
    ))
}

#[derive(Deserialize)]
pub(super) struct EditFileArgs {
    pub(super) path: String,
    pub(super) old_text: String,
    pub(super) new_text: String,
    #[serde(default)]
    pub(super) replace_all: bool,
}

pub(super) fn edit_file(arguments: &str) -> Result<String> {
    let args: EditFileArgs = parse(arguments)?;
    if args.old_text.is_empty() {
        bail!("old_text cannot be empty");
    }
    let path = resolve(&args.path);
    let source = fs::read_to_string(&path).with_context(|| format!("reading {}", args.path))?;
    let Some((updated, matches)) =
        apply_text_edit(&source, &args.old_text, &args.new_text, args.replace_all)
    else {
        bail!("old_text was not found in {}", args.path);
    };
    if matches > 1 && !args.replace_all {
        bail!(
            "old_text matches {matches} times in {}; add more context or set replace_all to true",
            args.path
        );
    }
    fs::write(&path, updated.as_bytes()).with_context(|| format!("writing {}", args.path))?;
    let replaced = if args.replace_all { matches } else { 1 };
    Ok(format!(
        "Replaced {replaced} occurrence{} in {}.",
        if replaced == 1 { "" } else { "s" },
        args.path
    ))
}

/// How many `multi_edit` calls may be batched at once.
const MAX_MULTI_EDITS: usize = 50;

#[derive(Deserialize)]
struct MultiEditItem {
    path: String,
    old_text: String,
    new_text: String,
    #[serde(default)]
    replace_all: bool,
}

#[derive(Deserialize)]
struct MultiEditArgs {
    edits: Vec<MultiEditItem>,
}

pub(super) fn multi_edit(arguments: &str) -> Result<String> {
    let edits = serde_json::from_str::<MultiEditArgs>(arguments)?
        .edits
        .len();
    let updates = multi_edit_replay(arguments)?;
    for (path, _, after) in &updates {
        fs::write(resolve(path), after.as_bytes()).with_context(|| format!("writing {path}"))?;
    }
    let files = updates
        .iter()
        .map(|(path, ..)| path)
        .collect::<std::collections::HashSet<_>>()
        .len();
    Ok(format!(
        "Applied {edits} edit{} across {files} file{}.",
        if edits == 1 { "" } else { "s" },
        if files == 1 { "" } else { "s" },
    ))
}

/// Validate and replay every edit against in-memory copies of the files: the
/// whole batch is refused up front, so no file is touched on a failure.
/// Returns `(path, contents before the batch, contents after)` per file.
fn multi_edit_replay(arguments: &str) -> Result<Vec<(String, String, String)>> {
    let args: MultiEditArgs = parse(arguments)?;
    if args.edits.len() > MAX_MULTI_EDITS {
        bail!(
            "too many edits ({}; the limit is {MAX_MULTI_EDITS})",
            args.edits.len()
        );
    }
    if args
        .edits
        .iter()
        .map(|edit| edit.new_text.len())
        .sum::<usize>()
        > MAX_WRITE_BYTES
    {
        bail!("combined new_text is too large (the limit is {MAX_WRITE_BYTES} bytes)");
    }
    let mut order: Vec<String> = Vec::new();
    let mut originals: HashMap<String, String> = HashMap::new();
    let mut sources: HashMap<String, String> = HashMap::new();
    for edit in &args.edits {
        if edit.old_text.is_empty() {
            bail!("{}: old_text cannot be empty", edit.path);
        }
        if !sources.contains_key(&edit.path) {
            let source = fs::read_to_string(resolve(&edit.path)).with_context(|| {
                format!(
                    "reading {}; multi_edit only edits existing files",
                    edit.path
                )
            })?;
            order.push(edit.path.clone());
            originals.insert(edit.path.clone(), source.clone());
            sources.insert(edit.path.clone(), source);
        }
        let updated = replace_one(&sources[&edit.path], edit)?;
        sources.insert(edit.path.clone(), updated);
    }
    Ok(order
        .into_iter()
        .map(|path| {
            let before = originals.remove(&path).unwrap_or_default();
            let after = sources.remove(&path).unwrap_or_default();
            (path, before, after)
        })
        .collect())
}

/// Apply one edit to a string with the same rules as `edit_file`.
fn replace_one(source: &str, edit: &MultiEditItem) -> Result<String> {
    let Some((updated, matches)) =
        apply_text_edit(source, &edit.old_text, &edit.new_text, edit.replace_all)
    else {
        bail!("old_text was not found in {}", edit.path);
    };
    if matches > 1 && !edit.replace_all {
        bail!(
            "old_text matches {matches} times in {}; add more context or set replace_all",
            edit.path
        );
    }
    Ok(updated)
}

/// Replacement that tolerates CRLF/LF differences between the caller's text
/// and the file: both sides are compared after normalizing to LF, inserted
/// text adopts the file's line endings, and only matched spans are rewritten
/// so untouched lines keep their exact bytes.
pub(super) fn apply_text_edit(
    source: &str,
    old: &str,
    new: &str,
    replace_all: bool,
) -> Option<(String, usize)> {
    // Byte-exact text covers the matching-endings case with no extra work.
    if source.contains(old) {
        let matches = source.matches(old).count();
        let updated = if replace_all {
            source.replace(old, new)
        } else {
            source.replacen(old, new, 1)
        };
        return Some((updated, matches));
    }
    // Endings can only be why a multi-line needle misses.
    if !old.contains('\n') && !old.contains('\r') {
        return None;
    }
    // Fast path for uniform line endings: direct replacement preserves exact bytes
    if source.contains("\r\n") {
        let old_crlf = old
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\n', "\r\n");
        if source.contains(&old_crlf) {
            let new_crlf = new
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .replace('\n', "\r\n");
            let matches = source.matches(&old_crlf).count();
            let updated = if replace_all {
                source.replace(&old_crlf, &new_crlf)
            } else {
                source.replacen(&old_crlf, &new_crlf, 1)
            };
            return Some((updated, matches));
        }
    } else {
        let old_lf = old.replace("\r\n", "\n").replace('\r', "\n");
        if source.contains(&old_lf) {
            let new_lf = new.replace("\r\n", "\n").replace('\r', "\n");
            let matches = source.matches(&old_lf).count();
            let updated = if replace_all {
                source.replace(&old_lf, &new_lf)
            } else {
                source.replacen(&old_lf, &new_lf, 1)
            };
            return Some((updated, matches));
        }
    }
    let (flat_source, map, crlf) = {
        let mut text = String::with_capacity(source.len());
        let mut map = Vec::with_capacity(source.len());
        for (index, ch) in source.char_indices() {
            // Windows text drops every '\r'; the '\n' below it stays, so CRLF
            // reads as LF. map holds the original byte offset of every kept
            // byte, so normalized byte ranges slice back into the source.
            if ch == '\r' {
                continue;
            }
            for _ in 0..ch.len_utf8() {
                map.push(index);
            }
            text.push(ch);
        }
        (text, map, source.contains("\r\n"))
    };
    let flat_old = old.replace("\r\n", "\n").replace('\r', "\n");
    if !flat_source.contains(&flat_old) {
        return None;
    }
    let new_text = {
        let flat_new = new.replace("\r\n", "\n").replace('\r', "\n");
        if crlf {
            flat_new.replace('\n', "\r\n")
        } else {
            flat_new
        }
    };
    let mut updated = String::with_capacity(source.len());
    let mut copied = 0;
    let mut matches = 0;
    for (at, matched) in flat_source.match_indices(&flat_old) {
        let mut start = map[at];
        if start > 0 && source.as_bytes()[start - 1] == b'\r' && flat_old.starts_with('\n') {
            start -= 1;
        }
        let start = start.max(copied);
        let end = if at + matched.len() == map.len() {
            source.len()
        } else {
            map[at + matched.len()].max(start)
        };
        updated.push_str(&source[copied..start]);
        updated.push_str(&new_text);
        copied = end;
        matches += 1;
        if !replace_all {
            break;
        }
    }
    updated.push_str(&source[copied..]);
    Some((updated, matches))
}

pub(super) fn multi_edit_preview(arguments: &str) -> ChangePreview {
    let updates = match multi_edit_replay(arguments) {
        Ok(updates) => updates,
        Err(error) => return preview_error(error),
    };
    ChangePreview {
        diffs: updates
            .iter()
            .map(|(path, before, after)| {
                FileDiff::new(path.as_str(), before.as_str(), after.as_str(), false)
            })
            .collect(),
        before: None,
        note: None,
    }
}

pub(super) fn multi_edit_applied(arguments: &str, targets: &[(String, bool)]) -> Vec<FileDiff> {
    let args: MultiEditArgs = match parse(arguments) {
        Ok(args) => args,
        Err(_) => return Vec::new(),
    };
    let mut reversed: Vec<&MultiEditItem> = args.edits.iter().rev().collect();
    let mut diffs = Vec::new();
    for (path, existed) in targets {
        let after = match fs::read_to_string(resolve(path)) {
            Ok(after) => after,
            Err(_) => continue,
        };
        let mut before = after.clone();
        reversed.retain(|edit| {
            if edit.path == *path {
                if let Some((text, _)) =
                    apply_text_edit(&before, &edit.new_text, &edit.old_text, edit.replace_all)
                {
                    before = text;
                }
                false
            } else {
                true
            }
        });
        if before == after {
            continue;
        }
        diffs.push(FileDiff::new(path.as_str(), &before, &after, !*existed));
    }
    diffs
}

pub fn change_preview(call: &ToolCall) -> ChangePreview {
    match call.function.name.as_str() {
        "write_file" => write_file_preview(&call.function.arguments),
        "edit_file" => edit_file_preview(&call.function.arguments),
        "multi_edit" => multi_edit_preview(&call.function.arguments),
        "apply_patch" => super::patch::apply_patch_preview(&call.function.arguments),
        _ => ChangePreview {
            diffs: Vec::new(),
            before: None,
            note: None,
        },
    }
}

/// Every file a write, edit or multi_edit touches, with whether each existed
/// before the call, so per-file diffs can be recovered after the batch runs.
pub fn edit_targets(call: &ToolCall) -> Vec<(String, bool)> {
    let arguments = match serde_json::from_str::<Value>(&call.function.arguments) {
        Ok(arguments) => arguments,
        Err(_) => return Vec::new(),
    };
    let mut targets: Vec<(String, bool)> = Vec::new();
    let seen = |path: &str, targets: &mut Vec<(String, bool)>| {
        if path.is_empty() || targets.iter().any(|(tracked, _)| tracked == path) {
            return;
        }
        let existed = resolve(path).exists();
        targets.push((path.to_owned(), existed));
    };
    if let Some(path) = arguments.get("path").and_then(Value::as_str) {
        seen(path, &mut targets);
    }
    if let Some(edits) = arguments.get("edits").and_then(Value::as_array) {
        for edit in edits {
            if let Some(path) = edit.get("path").and_then(Value::as_str) {
                seen(path, &mut targets);
            }
        }
    }
    targets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_all_walks_nested_files_and_honors_ignore() {
        let root = std::env::temp_dir().join(format!("yopes-read-all-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::write(root.join("a.txt"), "alpha\n").unwrap();
        fs::write(root.join("nested/b.txt"), "beta\n").unwrap();
        fs::write(root.join("skip.log"), "ignored line\n").unwrap();
        fs::write(root.join(".yopesignore"), "*.log\n").unwrap();
        let output = super::scoped_workspace(&root, || read_all(r#"{"path":"."}"#)).unwrap();
        assert!(output.contains("alpha"), "{output}");
        assert!(output.contains("beta"), "{output}");
        assert!(!output.contains("ignored line"), "{output}");
        let _ = fs::remove_dir_all(&root);
    }
}
