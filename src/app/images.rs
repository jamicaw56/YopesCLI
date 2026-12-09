use super::*;

/// The longest edge sent to a vision model, in pixels: larger images are
/// downscaled before encoding, so one file cannot dominate the context.
const MAX_IMAGE_DIMENSION: u32 = 1568;

/// Image file extensions the bundled decoders actually support: anything
/// else falls through to the composer as plain text.
const IMAGE_EXTENSIONS: [&str; 6] = [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"];

/// The file path of a pasted image, if it points at a readable image file:
/// trims whitespace and quotes, understands `file://` URIs with percent
/// escapes and Windows drive letters, and tolerates shell-escaped spaces.
pub(crate) fn pasted_image_path(value: &str) -> Option<String> {
    let trimmed = value.trim().trim_matches('"').trim_matches('\'');
    let candidate = match trimmed.strip_prefix("file://") {
        Some(rest) => {
            let rest = rest.strip_prefix("localhost").unwrap_or(rest);
            // `file:///C:/path` keeps the drive letter without the leading slash.
            let rest = if rest.starts_with('/')
                && rest.len() > 2
                && rest.as_bytes()[1].is_ascii_alphabetic()
                && rest.as_bytes()[2] == b':'
            {
                &rest[1..]
            } else {
                rest
            };
            percent_decode(rest)
        }
        None => trimmed.to_owned(),
    };
    for path in [candidate.clone(), candidate.replace("\\ ", " ")] {
        let lower = path.to_ascii_lowercase();
        if IMAGE_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
            && std::path::Path::new(&path).is_file()
        {
            return Some(path);
        }
    }
    None
}

/// Decode `%XX` escapes in a `file://` URI path.
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Ok(byte) = u8::from_str_radix(&value[index + 1..index + 3], 16)
        {
            out.push(byte);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Read the pixels of a `read_image` or `computer_use` result. The tool's text
/// result cannot carry binary data, so the app attaches the PNG to the tool
/// message itself.
pub(super) fn tool_image_attachment(call: &ToolCall, content: &str) -> Option<ImageAttachment> {
    let path = if call.function.name == "computer_use" {
        // The result names the screenshot it wrote after the actions.
        crate::tools::screenshot_path(content)?
    } else {
        let value: serde_json::Value = serde_json::from_str(&call.function.arguments).ok()?;
        value.get("path")?.as_str()?.trim().to_owned()
    };
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    let path = std::path::Path::new(path);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        // The tab's own working directory, scoped by the caller.
        crate::tools::workspace().join(path)
    };
    let mut image = image::open(&resolved).ok()?;
    if image.width() > MAX_IMAGE_DIMENSION || image.height() > MAX_IMAGE_DIMENSION {
        image = image.resize(
            MAX_IMAGE_DIMENSION,
            MAX_IMAGE_DIMENSION,
            image::imageops::FilterType::Triangle,
        );
    }
    let mut bytes = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .ok()?;
    let name = resolved.file_name().map_or_else(
        || "image.png".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    // A full desktop screenshot would eat a whole terminal of transcript, so
    // it arrives as a small pixel-art thumbnail (still the full image to the
    // model). Expansion reveals the rest of the rows.
    let thumbnail = call.function.name == "computer_use";
    Some(ImageAttachment {
        name,
        data: base64::engine::general_purpose::STANDARD.encode(bytes),
        thumbnail,
    })
}

/// The rows of one attachment.
fn rendered_rows(image: &ImageAttachment, width: u16) -> Vec<Line<'static>> {
    let unreadable = || {
        vec![Line::styled(
            " (image could not be shown)",
            Style::default().fg(Color::DarkGray),
        )]
    };
    let Some(rendered) = base64::engine::general_purpose::STANDARD
        .decode(image.data.trim())
        .ok()
        .and_then(|bytes| image::load_from_memory(&bytes).ok())
    else {
        return unreadable();
    };
    build_rows(&rendered.into_rgba8(), width, image.thumbnail)
}

/// Half-block pixel art of a pasted image: each TUI row shows two pixel
/// lines at once, through `▄` glyphs with per-span foreground and background.
#[cfg(test)]
fn build_image_rows(encoded: &str, cols: u16) -> Vec<Line<'static>> {
    let unreadable = || {
        Line::styled(
            " (image could not be shown)",
            Style::default().fg(Color::DarkGray),
        )
    };
    let decoded = match base64::engine::general_purpose::STANDARD.decode(encoded.trim()) {
        Ok(bytes) => bytes,
        Err(_) => return vec![unreadable()],
    };
    let rendered = match image::load_from_memory(&decoded) {
        Ok(image) => image.into_rgba8(),
        Err(_) => return vec![unreadable()],
    };
    build_rows(&rendered, cols, false)
}

/// Half-block rows of decoded pixels. A thumbnail caps the height so a
/// desktop screenshot does not flood the transcript.
pub(super) fn build_rows(
    rendered: &image::RgbaImage,
    cols: u16,
    thumbnail: bool,
) -> Vec<Line<'static>> {
    let cols = u64::from(cols).max(1);
    let (width, height) = (
        u64::from(rendered.width().max(1)),
        u64::from(rendered.height().max(1)),
    );
    // One `▄` is one pixel wide and carries two pixel rows, and a cell is
    // twice as tall as wide, so pixels are square: `cols` pixels across keep
    // the aspect. The height cap shrinks the width too, instead of squashing.
    let max_rows: u64 = if thumbnail { 24 } else { 60 };
    let (target_w, target_h) = if height * cols > max_rows * width {
        ((width * max_rows / height).max(1), max_rows)
    } else {
        (cols, (height * cols / width).max(1))
    };
    // Lanczos keeps edges readable: the fast thumbnail filter blurred text in
    // screenshots, which read as pixelation on top of the half-block limit.
    let scaled = image::imageops::resize(
        rendered,
        target_w as u32,
        target_h as u32,
        image::imageops::FilterType::Lanczos3,
    );
    let row_pairs = scaled.height().div_ceil(2);
    let mut rows = Vec::with_capacity(row_pairs as usize);
    let cols = scaled.width() as usize;
    for pair in 0..row_pairs {
        let top_y = (pair * 2).min(scaled.height() - 1);
        let bottom_y = (top_y + 1).min(scaled.height() - 1);
        let mut spans = Vec::with_capacity(cols);
        for x in 0..scaled.width() {
            spans.push(Span::styled(
                "▄",
                Style::default()
                    .fg(pixel_color(scaled.get_pixel(x, bottom_y)))
                    .bg(pixel_color(scaled.get_pixel(x, top_y))),
            ));
        }
        rows.push(Line::from(spans));
    }
    rows
}

pub(super) fn pixel_color(pixel: &image::Rgba<u8>) -> Color {
    let [red, green, blue, _] = pixel.0;
    Color::Rgb(red, green, blue)
}

impl App {
    /// A clipboard read arrived: queue it as an image or insert its text.
    pub(crate) fn on_paste_image(&mut self, result: Result<(String, String), String>) -> Action {
        match result {
            Ok((kind, payload)) => {
                if kind == "text" {
                    // The same route as a bracketed paste keeps the caret,
                    // connect fields and help overlay behaving the same.
                    self.handle_paste(&payload);
                } else if self.setting_edit.is_some() {
                    // A settings field holds one value, and one of these is a
                    // URL or a path: an image on the clipboard is said so
                    // instead of being attached to the message behind it.
                    self.info("The settings field takes text · the clipboard holds an image");
                } else {
                    self.attach_pasted_image_data(None, payload);
                }
            }
            Err(error) => self.error(error),
        }
        Action::None
    }

    /// Queue a pasted image: the composer shows a `[Image N]` placeholder,
    /// the real path stays hidden in the map for the swap-back at submit.
    /// The number counts per prompt: `attachments` drain on send, so the
    /// next paste is `[Image 1]` again.
    pub(crate) fn attach_pasted_image_data(&mut self, path: Option<String>, data: String) {
        let attachment = format!("paste-{}.png", self.next_image);
        self.next_image += 1;
        let placeholder = format!("[Image {}]", self.attachments.len() + 1);
        self.attachments.push(ImageAttachment {
            name: attachment.clone(),
            data,
            thumbnail: false,
        });
        self.image_paths
            .insert(placeholder.clone(), PastedImage { path, attachment });
        self.input.insert_str(&placeholder);
        self.info(format!(
            "{placeholder} attached — send it with the next message."
        ));
    }

    /// Swap `[Image N]` placeholders back to their real paths on submit: the
    /// model and the transcript see the path, the composer never did.
    pub(crate) fn resolve_image_placeholders(&mut self, mut value: String) -> String {
        for (placeholder, pasted) in self.image_paths.drain() {
            let replacement = pasted.path.as_deref().unwrap_or_default();
            value = value.replace(placeholder.as_str(), replacement);
        }
        value
    }

    /// Backspace over a whole `[Image N]` token: drops it, its map entry, and
    /// the queued attachment. `false` when no token sits before the cursor.
    pub(crate) fn remove_pasted_image_token(&mut self) -> bool {
        if self.input.selection().is_some() {
            return false;
        }
        let Some(placeholder) = self
            .image_paths
            .keys()
            .find(|placeholder| self.input.before_cursor().ends_with(placeholder.as_str()))
            .cloned()
        else {
            return false;
        };
        let end = self.input.cursor;
        let start = end - placeholder.len();
        self.input.value.replace_range(start..end, "");
        self.input.cursor = start;
        if let Some(pasted) = self.image_paths.remove(&placeholder) {
            self.attachments
                .retain(|image| image.name != pasted.attachment);
        }
        true
    }

    /// Drop every pending pasted image: the composer was cleared wholesale.
    pub(crate) fn discard_pasted_images(&mut self) {
        self.image_paths.clear();
        self.attachments.clear();
    }

    /// Render any not-yet-cached pasted image for a terminal width.
    ///
    /// The transcript loop only reads the session, so rows are prepared here
    /// beforehand and the loop then extends its lines from this cache.
    pub(crate) fn warm_image_cache(&mut self, width: u16) {
        if self.image_width != width {
            self.image_rows.clear();
            self.image_width = width;
        }
        // Keys are image names at one width (the width change above clears
        // them), so the map is bounded by the images in the session. Only the
        // images not yet rendered are looked up, with no per-frame key String
        // for the ones already cached.
        let mut rows = std::mem::take(&mut self.image_rows);
        for message in &self.session.messages {
            for image in &message.images {
                if !rows.contains_key(image.name.as_str()) {
                    rows.insert(image.name.clone(), rendered_rows(image, width));
                }
            }
        }
        self.image_rows = rows;
    }

    /// The cached half-block rows of one pasted image, if rendered for the
    /// current terminal width.
    pub(crate) fn cached_image(&self, name: &str) -> Option<&[Line<'static>]> {
        self.image_rows.get(name).map(Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::{build_image_rows, tool_image_attachment};
    use crate::session::ToolCall;
    use base64::Engine as _;

    fn tiny_png() -> Vec<u8> {
        let png = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(2, 2, |_, _| {
            image::Rgb([255u8, 0, 0])
        }));
        let mut bytes = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut bytes);
        png.write_to(&mut cursor, image::ImageFormat::Png).unwrap();
        bytes
    }

    fn paste_fixture(name: &str) -> std::path::PathBuf {
        // A process id and a timestamp: two test binaries running at once
        // cannot delete each other's paste fixture halfway through a case.
        let path = crate::temp::unique_path(&format!("yopes-paste-{name}"), "png");
        std::fs::write(&path, tiny_png()).unwrap();
        path
    }

    #[test]
    fn a_computer_use_result_attaches_its_screenshot() {
        let path = std::env::temp_dir().join(format!("yopes-cu-shot-{}.png", std::process::id()));
        std::fs::write(&path, tiny_png()).unwrap();
        let call = ToolCall::new("call_cu", "computer_use", r#"{"action":"look"}"#);
        let content = format!(
            "Action: look\nActions run: none\nFrame: (0, 0) 1920x1080 screen pixels\nDesktop: (0, 0) 1920x1080\nCursor: (10, 20)\nAfter: {}",
            path.display()
        );
        let attachment = tool_image_attachment(&call, &content).expect("the screenshot attaches");
        // A desktop capture is a thumbnail: the transcript caps its rows.
        assert!(attachment.thumbnail);
        assert!(attachment.name.ends_with(".png"), "{}", attachment.name);
        // No After line means nothing to attach, and no guessing.
        assert!(tool_image_attachment(&call, "Error: no desktop").is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn pasted_paths_show_placeholders_that_number_per_prompt() {
        let mut app = crate::app::turn::tests::test_app();
        let first = paste_fixture("one");
        let second = paste_fixture("two");
        app.handle_paste(&first.display().to_string());
        app.handle_paste("just text");
        app.handle_paste(&second.display().to_string());
        assert_eq!(
            app.input.before_cursor(),
            "[Image 1]just text[Image 2]".to_string()
        );
        assert_eq!(app.attachments.len(), 2);
        assert_eq!(app.image_paths.len(), 2);
        std::fs::remove_file(&first).ok();
        std::fs::remove_file(&second).ok();
    }

    #[test]
    fn submit_swaps_placeholders_back_and_resets_the_numbering() {
        let mut app = crate::app::turn::tests::test_app();
        let path = paste_fixture("three");
        app.handle_paste(&path.display().to_string());
        let value = app.input.take();
        let resolved = app.resolve_image_placeholders(value);
        assert_eq!(resolved, path.display().to_string());
        assert!(app.image_paths.is_empty());
        // The real submit drains the attachments into the message as well.
        app.attachments.clear();
        // The numbering restarts for the next prompt.
        app.handle_paste(&path.display().to_string());
        assert!(app.input.before_cursor().ends_with("[Image 1]"));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn file_uris_with_escaped_spaces_paste_as_placeholders() {
        let mut app = crate::app::turn::tests::test_app();
        let path = paste_fixture("space test");
        let uri = format!("file://{}", path.display()).replace(' ', "%20");
        app.handle_paste(&uri);
        assert!(app.input.before_cursor().ends_with("[Image 1]"));
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn backspace_deletes_a_whole_placeholder_and_its_map_entry() {
        let mut app = crate::app::turn::tests::test_app();
        let path = paste_fixture("backspace");
        app.handle_paste(&path.display().to_string());
        assert!(app.input.before_cursor().ends_with("[Image 1]"));
        assert!(app.remove_pasted_image_token());
        assert_eq!(app.input.before_cursor(), "");
        assert!(app.image_paths.is_empty());
        assert!(app.attachments.is_empty());
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn non_image_pastes_stay_plain_text() {
        let mut app = crate::app::turn::tests::test_app();
        app.handle_paste("src/lib.rs is a plain path");
        assert_eq!(app.input.before_cursor(), "src/lib.rs is a plain path");
        assert!(app.attachments.is_empty());
        assert!(app.image_paths.is_empty());
    }

    #[test]
    fn an_image_renders_as_half_block_pixel_rows() {
        use ratatui::style::Color;

        let png = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(2, 2, |_, _| {
            image::Rgb([255u8, 0, 0])
        }));
        let mut bytes = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut bytes);
        png.write_to(&mut cursor, image::ImageFormat::Png).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);

        let rows = build_image_rows(&data, 2);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].spans.len(), 2);
        assert_eq!(rows[0].spans[0].content, "▄");
        assert_eq!(rows[0].spans[0].style.fg, Some(Color::Rgb(255, 0, 0)));
        assert_eq!(rows[0].spans[1].style.fg, Some(Color::Rgb(255, 0, 0)));
    }

    /// A row never exceeds the asked columns (the frame would clip it), and
    /// pixels stay square: one row pair is two pixel rows of one cell width.
    #[test]
    fn rows_fit_the_width_and_keep_the_aspect() {
        let wide = image::RgbaImage::from_fn(200, 100, |_, _| image::Rgba([9, 9, 9, 255]));
        let rows = super::build_rows(&wide, 20, false);
        assert!(rows.iter().all(|row| row.spans.len() == 20));
        assert_eq!(rows.len(), 5, "20x10 pixels is 5 row pairs");
        // A desktop capture caps at 12 row pairs and narrows with it.
        let desktop = image::RgbaImage::from_fn(1920, 1080, |_, _| image::Rgba([9, 9, 9, 255]));
        let rows = super::build_rows(&desktop, 90, true);
        assert_eq!(rows.len(), 12);
        assert_eq!(rows[0].spans.len(), 42, "24 rows of 16:9 are 42 wide");
    }
}
