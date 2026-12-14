use super::images::pasted_image_path;
use super::*;

impl App {
    pub(crate) fn handle_paste(&mut self, value: &str) {
        if self.approval.is_some() {
            return;
        }
        // A typed-value row is the field in focus: a pasted URL belongs in it,
        // not in the composer underneath the popup.
        if let Some(edit) = self.setting_edit.as_mut() {
            if edit.editor.multiline {
                edit.input.insert_str(value);
            } else {
                // One field is one line: a multi-line paste lands as spaces
                // instead of splitting a URL across rows.
                edit.input.insert_str(&value.replace('\n', " "));
            }
            return;
        }
        if let Some(connect) = self.connect.as_mut() {
            let clean = value
                .chars()
                .filter(|character| !character.is_control())
                .collect::<String>();
            match connect.stage {
                ConnectStage::ApiKey => connect.api_key.push_str(&clean),
                ConnectStage::Password | ConnectStage::Unlock => connect.password.push_str(&clean),
                ConnectStage::Endpoint => connect.custom_endpoint.push_str(&clean),
                ConnectStage::ModelsEndpoint => connect.custom_models_url.push_str(&clean),
                ConnectStage::CustomToken => connect.custom_token.push_str(&clean),
                ConnectStage::ModelId => connect.custom_model_id.push_str(&clean),
                ConnectStage::ModelName => connect.custom_model_name.push_str(&clean),
                ConnectStage::ModelContextWindow => {
                    connect.custom_model_context_window.push_str(&clean);
                    connect.select_custom_context();
                }
                ConnectStage::Providers | ConnectStage::Models => {
                    connect.filter.push_str(&clean);
                    connect.selected = 0;
                }
                ConnectStage::RenameProvider => connect.custom_name.push_str(&clean),
                ConnectStage::AddProvider => {
                    if let Some(target) = connect.active_add_provider_field_mut() {
                        target.push_str(&clean);
                    }
                }
                ConnectStage::CustomModels => {}
            }
            return;
        }
        // A pasted song/URL belongs to the focused music search, not the
        // message composer underneath it. Keep control codes out of the row.
        if self.music_enabled
            && self.music.open
            && self.music.focused
            && self.music.area.is_some()
            && !self.settings_open
            && !self.customize_open
            && !self.show_help
        {
            self.music
                .input
                .extend(value.chars().filter(|c| !c.is_control()));
            return;
        }
        if !self.show_help && !self.settings_open && !self.customize_open {
            if let Some(path) = pasted_image_path(value) {
                if let Ok(bytes) = std::fs::read(&path) {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let mut png_bytes = std::io::Cursor::new(Vec::new());
                        if img
                            .write_to(&mut png_bytes, image::ImageFormat::Png)
                            .is_ok()
                        {
                            use base64::Engine;
                            let data = base64::engine::general_purpose::STANDARD
                                .encode(png_bytes.into_inner());
                            self.attach_pasted_image_data(Some(path), data);
                            return;
                        }
                    }
                }
            }
            self.input.insert_str(value);
            self.reset_palette();
        }
    }

    /// The item a click landed on, when a popup drew a row at that screen row.
    fn clicked_row(&self, row: u16) -> Option<usize> {
        self.list_hits
            .borrow()
            .iter()
            .find(|(hit, _)| *hit == row)
            .map(|&(_, index)| index)
    }

    pub(crate) fn handle_mouse(&mut self, mouse: MouseEvent) -> Action {
        // Right-click pastes: terminals swallow Ctrl+V (Windows Terminal does
        // a text-only paste before the app ever sees the key), but captured
        // mouse events always arrive. The clipboard read prefers an image and
        // falls back to text.
        if mouse.kind == MouseEventKind::Down(MouseButton::Right) {
            return Action::PasteImage;
        }
        // The run viewer captures the wheel so a live subagent reads without
        // scrolling the transcript beneath it.
        if self.subagent_view.is_some() {
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    self.subagent_scroll = self.subagent_scroll.saturating_sub(3)
                }
                MouseEventKind::ScrollDown => self.subagent_scroll += 3,
                _ => {}
            }
            return Action::None;
        }
        if let Some(approval) = self.approval.as_mut() {
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    approval.scroll = approval.scroll.saturating_sub(3);
                }
                MouseEventKind::ScrollDown => {
                    approval.scroll = approval.scroll.saturating_add(3);
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    let popup = approval.popup_area.get();
                    if popup.width > 0 && popup.height > 0 {
                        if mouse.row == popup.y.saturating_add(popup.height).saturating_sub(1) {
                            let rel_x = mouse.column.saturating_sub(popup.x);
                            if rel_x < 13 {
                                return self.approve_pending_tool(false);
                            } else if rel_x < 25 {
                                return self.approve_pending_tool(true);
                            } else if rel_x < 43 {
                                self.tools_mode = ToolsMode::Auto;
                                self.info(
                                    "Permission: yolo — all commands and edits run automatically",
                                );
                                return self.approve_pending_tool(true);
                            } else {
                                return self.deny_pending_tool();
                            }
                        } else if mouse.column >= popup.x
                            && mouse.column < popup.x + popup.width
                            && mouse.row >= popup.y
                            && mouse.row < popup.y + popup.height
                        {
                            return self.approve_pending_tool(false);
                        } else {
                            return self.deny_pending_tool();
                        }
                    }
                    return self.approve_pending_tool(false);
                }
                _ => {}
            }
            return Action::None;
        }
        if let Some(connect) = self.connect.as_mut() {
            if connect.stage == ConnectStage::AddProvider {
                if let MouseEventKind::Down(MouseButton::Left) = mouse.kind {
                    if let Some(field) = connect.field_at_mouse(mouse.column, mouse.row) {
                        connect.add_provider_field = field;
                        if field == AddProviderField::Done {
                            return self.submit_add_provider();
                        }
                    }
                }
                return Action::None;
            }
            match mouse.kind {
                MouseEventKind::ScrollUp => self.connect_move(false),
                MouseEventKind::ScrollDown => self.connect_move(true),
                MouseEventKind::Down(MouseButton::Left) => {
                    if let Some(index) = connect.item_at_mouse(mouse.column, mouse.row) {
                        if connect.stage == ConnectStage::ModelContextWindow {
                            connect.context_row = index;
                        } else {
                            connect.selected = index;
                        }
                        return self.select_connect_item();
                    }
                }
                _ => {}
            }
            return Action::None;
        }
        // The sidebar captures the wheel when its run list outgrows the
        // terminal: scrolling up reveals the earlier runs, scrolling down
        // returns to the newest. Open pickers keep their own wheel handling.
        if let Some(&(x, y, width, height)) = self.sidebar_area.as_ref() {
            let over_sidebar = mouse.column >= x
                && mouse.column < x + width
                && mouse.row >= y
                && mouse.row < y + height;
            if over_sidebar
                && self.model_picker.is_none()
                && self.session_picker.is_none()
                && self.revert_picker.is_none()
                && self.timeline_picker.is_none()
                && self.agents_picker.is_none()
            {
                match mouse.kind {
                    MouseEventKind::ScrollUp => {
                        self.sidebar_scroll = self.sidebar_scroll.saturating_add(3);
                        // The wheel is spent here: the transcript underneath
                        // must not scroll the same event.
                        return Action::None;
                    }
                    MouseEventKind::ScrollDown => {
                        self.sidebar_scroll = self.sidebar_scroll.saturating_sub(3);
                        return Action::None;
                    }
                    _ => {}
                }
            }
        }
        // Music sidebar: clicks hit transport buttons or focus the sidebar;
        // clicks outside return focus to the composer.
        if self.music_enabled && self.music.open {
            if let Some((mx, my, mw, mh)) = self.music.area {
                let over_music = mouse.column >= mx
                    && mouse.column < mx + mw
                    && mouse.row >= my
                    && mouse.row < my + mh;
                if over_music {
                    if let MouseEventKind::Down(MouseButton::Left) = mouse.kind {
                        self.music.focused = true;
                        let hit = self
                            .music
                            .button_hits
                            .iter()
                            .find(|&&(row, x0, x1, _)| {
                                row == mouse.row && mouse.column >= x0 && mouse.column < x1
                            })
                            .map(|&(_, _, _, btn)| btn);
                        if let Some(btn) = hit {
                            match btn {
                                crate::music::MusicButton::TogglePause => {
                                    self.music.toggle_pause();
                                }
                                crate::music::MusicButton::Stop => self.music.stop(),
                                crate::music::MusicButton::Next => self.music.next(),
                                crate::music::MusicButton::VolDown => self.music.volume_down(),
                                crate::music::MusicButton::VolUp => self.music.volume_up(),
                                crate::music::MusicButton::Close => {
                                    self.music.open = false;
                                    self.music.focused = false;
                                }
                            }
                        }
                        return Action::None;
                    }
                } else if let MouseEventKind::Down(MouseButton::Left) = mouse.kind {
                    self.music.focused = false;
                }
            }
        }
        // Sidebar runs: a click opens that run in the viewer.
        if let Some(index) = self
            .sidebar_hits
            .iter()
            .find(|(start, end, hit_row, _)| {
                mouse.row == *hit_row && mouse.column >= *start && mouse.column < *end
            })
            .map(|&(_, _, _, index)| index)
        {
            self.subagent_view = Some(index);
            self.subagent_scroll = 0;
            return Action::None;
        }
        if self.model_picker.is_some() {
            let count = self.model_picker_count();
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    if let Some(picker) = self.model_picker.as_mut() {
                        picker.selected = picker.selected.saturating_sub(1);
                    }
                    return Action::None;
                }
                MouseEventKind::ScrollDown => {
                    if let Some(picker) = self.model_picker.as_mut() {
                        picker.selected = (picker.selected + 1).min(count.saturating_sub(1));
                    }
                    return Action::None;
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    let selected = self
                        .clicked_row(mouse.row)
                        .or_else(|| self.model_picker.as_ref().map(|p| p.selected))
                        .unwrap_or_default();
                    let matches = self.model_matches();
                    let picked = matches
                        .get(selected.min(count.saturating_sub(1)))
                        .map(|model| (*model).clone());
                    self.model_picker = None;
                    if let Some(model) = picked {
                        self.pick_model(model);
                    }
                    return Action::None;
                }
                _ => {}
            }
            return Action::None;
        }
        if self.session_picker.is_some() {
            let count = self.session_picker_count();
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    if let Some(picker) = self.session_picker.as_mut() {
                        picker.selected = picker.selected.saturating_sub(1);
                    }
                    return Action::None;
                }
                MouseEventKind::ScrollDown => {
                    if let Some(picker) = self.session_picker.as_mut() {
                        picker.selected = (picker.selected + 1).min(count.saturating_sub(1));
                    }
                    return Action::None;
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    let selected = self
                        .clicked_row(mouse.row)
                        .or_else(|| self.session_picker.as_ref().map(|p| p.selected))
                        .unwrap_or_default();
                    let sessions = self.session_matches();
                    let picked = sessions
                        .get(selected.min(count.saturating_sub(1)))
                        .map(|session| session.path.clone());
                    self.session_picker = None;
                    if let Some(path) = picked {
                        self.switch_session(path);
                    }
                    return Action::None;
                }
                _ => {}
            }
            return Action::None;
        }
        if self.revert_picker.is_some() {
            let count = self.revert_picker_count();
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    if let Some(picker) = self.revert_picker.as_mut() {
                        picker.selected = picker.selected.saturating_sub(1);
                    }
                    return Action::None;
                }
                MouseEventKind::ScrollDown => {
                    if let Some(picker) = self.revert_picker.as_mut() {
                        picker.selected = (picker.selected + 1).min(count.saturating_sub(1));
                    }
                    return Action::None;
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    let selected = self
                        .clicked_row(mouse.row)
                        .or_else(|| self.revert_picker.as_ref().map(|p| p.selected))
                        .unwrap_or_default();
                    let matches = self.revert_matches();
                    let picked = matches
                        .get(selected.min(count.saturating_sub(1)))
                        .map(|(index, _)| *index);
                    self.revert_picker = None;
                    if let Some(index) = picked {
                        self.perform_revert(index);
                    }
                    return Action::None;
                }
                _ => {}
            }
            return Action::None;
        }
        if self.timeline_picker.is_some() {
            let count = self.timeline_picker_count();
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    if let Some(picker) = self.timeline_picker.as_mut() {
                        picker.selected = picker.selected.saturating_sub(1);
                    }
                    return Action::None;
                }
                MouseEventKind::ScrollDown => {
                    if let Some(picker) = self.timeline_picker.as_mut() {
                        picker.selected = (picker.selected + 1).min(count.saturating_sub(1));
                    }
                    return Action::None;
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    let selected = self
                        .clicked_row(mouse.row)
                        .or_else(|| self.timeline_picker.as_ref().map(|p| p.selected))
                        .unwrap_or_default();
                    let matches = self.timeline_matches();
                    let picked = matches
                        .get(selected.min(count.saturating_sub(1)))
                        .map(|(index, _)| *index);
                    self.timeline_picker = None;
                    if let Some(index) = picked {
                        self.jump_to_prompt(index);
                    }
                    return Action::None;
                }
                _ => {}
            }
            return Action::None;
        }
        if self.palette_open() {
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    self.palette_move(false);
                    return Action::None;
                }
                MouseEventKind::ScrollDown => {
                    self.palette_move(true);
                    return Action::None;
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    // A click runs the command under the pointer, not the one
                    // the arrows left highlighted.
                    if let Some(index) = self.clicked_row(mouse.row) {
                        self.palette_index = index;
                    }
                    return self.palette_accept();
                }
                _ => {}
            }
            return Action::None;
        }
        // Tab bar clicks: the tab row refills the hit-boxes every draw. `×`
        // closes that tab, `+` opens one, the label switches to it.
        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
            let column = mouse.column;
            if let Some(&(_, _, _, index)) =
                self.tab_close_hits.iter().find(|(start, end, hit_row, _)| {
                    mouse.row == *hit_row && column >= *start && column < *end
                })
            {
                self.close_tab_at(index);
                return Action::None;
            }
            if let Some((start, end, hit_row)) = self.tab_new_hit {
                if mouse.row == hit_row && column >= start && column < end {
                    self.open_tab();
                    return Action::None;
                }
            }
            if let Some(&(_, _, _, index)) =
                self.tab_hits.iter().find(|(start, end, hit_row, _)| {
                    mouse.row == *hit_row && column >= *start && column < *end
                })
            {
                self.select_tab(index);
                return Action::None;
            }
        }
        if self.show_help {
            match mouse.kind {
                MouseEventKind::ScrollUp => self.help_scroll = self.help_scroll.saturating_sub(3),
                MouseEventKind::ScrollDown => self.help_scroll = self.help_scroll.saturating_add(3),
                _ => {}
            }
            return Action::None;
        }
        if let Some(target) = self.composer_area {
            let inside = mouse.column >= target.x
                && mouse.column < target.x + target.width
                && mouse.row >= target.y
                && mouse.row < target.y + target.height;

            if inside && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
                let rel_x = (mouse.column - target.x) as usize;
                let rel_y = (mouse.row - target.y) as usize + self.input_scroll;
                let pos = self
                    .input
                    .pos_at_coords(rel_x, rel_y, target.width as usize);
                self.input.selection_anchor = Some(pos);
                self.input.cursor = pos;
                return Action::None;
            }

            if matches!(mouse.kind, MouseEventKind::Drag(MouseButton::Left))
                && (inside || self.input.selection_anchor.is_some())
            {
                let clamped_col = mouse
                    .column
                    .clamp(target.x, target.x + target.width.saturating_sub(1));
                let rel_x = (clamped_col - target.x) as usize;
                let rel_y = if mouse.row < target.y {
                    self.input_scroll
                } else {
                    let r = (mouse.row - target.y).min(target.height.saturating_sub(1));
                    r as usize + self.input_scroll
                };
                let pos = self
                    .input
                    .pos_at_coords(rel_x, rel_y, target.width as usize);
                if self.input.selection_anchor.is_none() {
                    self.input.selection_anchor = Some(self.input.cursor);
                }
                self.input.cursor = pos;
                return Action::None;
            }
        }
        // The wheel over the progress panel scrolls its own task window
        // instead of the transcript behind it.
        if !self.progress_collapsed {
            if let Some((x, y, width, height)) = self.progress_area {
                let inside = mouse.column >= x
                    && mouse.column < x.saturating_add(width)
                    && mouse.row >= y
                    && mouse.row < y.saturating_add(height);
                if inside {
                    match mouse.kind {
                        MouseEventKind::ScrollUp => {
                            self.progress_scroll = Some(self.progress_start.saturating_sub(1));
                            return Action::None;
                        }
                        MouseEventKind::ScrollDown => {
                            self.progress_scroll = Some(self.progress_start.saturating_add(1));
                            return Action::None;
                        }
                        _ => {}
                    }
                }
            }
        }
        // Text selection over the transcript. A tool result still opens on a
        // plain click, but a click that starts a drag selects text instead:
        // the two gestures are told apart by what the pointer does next, so
        // the click is held back until the button comes up.
        // The "↓ N more" hint on the footer rule is a button: it takes the
        // reader back to the newest output, the same as Ctrl+End.
        if let Some(hint) = self.tail_hint_area {
            let on_hint = mouse.column >= hint.x
                && mouse.column < hint.x.saturating_add(hint.width)
                && mouse.row >= hint.y
                && mouse.row < hint.y.saturating_add(hint.height);
            if on_hint && matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
                self.jump_to_tail();
                return Action::None;
            }
        }
        if let Some(area) = self.transcript_area {
            let inside = mouse.column >= area.x
                && mouse.column < area.x.saturating_add(area.width)
                && mouse.row >= area.y
                && mouse.row < area.y.saturating_add(area.height);
            let cell = |row: u16, column: u16| {
                (
                    self.scroll + usize::from(row.saturating_sub(area.y)),
                    column.saturating_sub(area.x),
                )
            };
            match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) if inside => {
                    self.text_selection = Some(crate::app::TextSelection {
                        anchor: cell(mouse.row, mouse.column),
                        head: cell(mouse.row, mouse.column),
                    });
                    return Action::None;
                }
                MouseEventKind::Drag(MouseButton::Left) => {
                    if let Some(selection) = self.text_selection.as_mut() {
                        // A drag past the edge keeps selecting: the row is
                        // clamped to the transcript instead of the drag dying.
                        let row = mouse
                            .row
                            .clamp(area.y, area.y.saturating_add(area.height.saturating_sub(1)));
                        let column = mouse
                            .column
                            .clamp(area.x, area.x.saturating_add(area.width.saturating_sub(1)));
                        selection.head = cell(row, column);
                    }
                    return Action::None;
                }
                MouseEventKind::Up(MouseButton::Left) => {
                    let selected = self.text_selection.take();
                    if let Some(selection) = selected {
                        // A press and release on one cell is a click, not a
                        // selection: it keeps its old meaning below.
                        if selection.anchor == selection.head {
                            if inside && self.progress_row != Some(mouse.row) {
                                self.toggle_output_at(mouse.row);
                            }
                        }
                    }
                    // The highlight is redrawn on the next frame, so the text
                    // is taken from the copy the last frame built: whatever
                    // was painted is what lands on the clipboard.
                    if let Some(text) = self.selection_text.take() {
                        let dragged = selected.is_some_and(|s| s.anchor != s.head);
                        if dragged && !text.trim().is_empty() {
                            self.info(format!(
                                "Copied {} characters to clipboard",
                                text.chars().count()
                            ));
                            return Action::CopyClipboard(text);
                        }
                    }
                    return Action::None;
                }
                _ => {}
            }
        }
        match mouse.kind {
            MouseEventKind::ScrollUp => self.scroll_up(3),
            MouseEventKind::ScrollDown => self.scroll_down(3),
            MouseEventKind::Down(MouseButton::Left) => {
                if self.progress_row == Some(mouse.row) {
                    // Folding and unfolding hands the window back to the
                    // follow-the-current-task rule.
                    self.progress_collapsed = !self.progress_collapsed;
                    self.progress_scroll = None;
                } else {
                    self.toggle_output_at(mouse.row);
                }
            }
            _ => {}
        }
        Action::None
    }

    /// Expand or collapse the tool output drawn on a screen row.
    pub(crate) fn toggle_output_at(&mut self, row: u16) {
        let Some((_, call_id)) = self
            .output_rows
            .iter()
            .find(|(line, _)| *line == row)
            .cloned()
        else {
            return;
        };
        if !self.expanded.remove(&call_id) {
            self.expanded.insert(call_id);
        }
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> Action {
        if key.kind == KeyEventKind::Release {
            return Action::None;
        }
        // Any editing key arms the composer caret animation; it settles on its
        // own after a few ticks. Modifier chords are commands, not typing.
        if !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && matches!(
                key.code,
                KeyCode::Char(_) | KeyCode::Backspace | KeyCode::Delete | KeyCode::Enter
            )
        {
            self.typing_pulse = Some(self.spinner);
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('q' | 'Q'))
        {
            self.should_quit = true;
            return Action::Quit;
        }
        // A typed-value field owns the keyboard while it is open: typing,
        // its own paste keys, and Esc to leave. Ctrl+Q above stays global, so
        // a field cannot swallow the way out of the app.
        if self.setting_edit.is_some() {
            if key.modifiers.contains(KeyModifiers::CONTROL)
                && matches!(key.code, KeyCode::Char('c' | 'C') | KeyCode::Null)
            {
                // Ctrl+C means copy, the way it does in the composer: the
                // selection, or the whole value. Esc is how the field closes.
                let text = self.setting_edit.as_ref().map(|edit| {
                    edit.input
                        .selected_text()
                        .map_or_else(|| edit.input.value.clone(), str::to_owned)
                });
                return match text.filter(|text| !text.is_empty()) {
                    Some(text) => {
                        self.info("Copied the field text to clipboard");
                        Action::CopyClipboard(text)
                    }
                    None => Action::None,
                };
            }
            return self.handle_setting_edit_key(key);
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('c' | 'C') | KeyCode::Null)
        {
            if let Some(selected) = self.input.selected_text() {
                if !selected.is_empty() {
                    let text = selected.to_owned();
                    self.info("Copied selection to clipboard");
                    return Action::CopyClipboard(text);
                }
            }
            if !self.input.value.is_empty() {
                let text = self.input.value.clone();
                self.info("Copied input to clipboard");
                return Action::CopyClipboard(text);
            }
            if self.is_streaming() {
                return self.stop_streaming();
            }
            self.should_quit = true;
            return Action::Quit;
        }
        // Alt+M toggles the music player sidebar when enabled in settings.
        if self.connect.is_none()
            && self.approval.is_none()
            && key.modifiers.contains(KeyModifiers::ALT)
            && matches!(key.code, KeyCode::Char('m' | 'M'))
        {
            if !self.music_enabled {
                self.info("Music player is disabled · enable it in /settings or /set music on");
            } else if !self.music.open {
                self.music.open = true;
                self.music.focused = true;
            } else if !self.music.focused {
                self.music.focused = true;
            } else {
                self.music.open = false;
                self.music.focused = false;
            }
            return Action::None;
        }
        // Focused music sidebar captures typing and transport keys only while
        // it is actually visible on screen and no modal is open.
        if self.music_enabled
            && self.music.open
            && self.music.focused
            && self.music.area.is_some()
            && self.connect.is_none()
            && self.approval.is_none()
            && !self.settings_open
            && !self.customize_open
        {
            match key.code {
                KeyCode::Esc => {
                    self.music.focused = false;
                }
                KeyCode::Enter => {
                    let query = std::mem::take(&mut self.music.input);
                    if query.trim().is_empty() {
                        self.music.toggle_pause();
                    } else {
                        self.music.play_or_queue(query);
                    }
                }
                KeyCode::Backspace => {
                    self.music.input.pop();
                }
                KeyCode::Char(' ') if self.music.input.is_empty() => {
                    self.music.toggle_pause();
                }
                KeyCode::Up if self.music.input.is_empty() => {
                    self.music.volume_up();
                }
                KeyCode::Down if self.music.input.is_empty() => {
                    self.music.volume_down();
                }
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    self.music.input.push(c);
                }
                _ => {}
            }
            return Action::None;
        }
        // Session tabs: Ctrl+T opens, Alt+W closes, Alt+arrows and Alt+1..9
        // switch. Guarded against the connect modal so a new tab never
        // inherits an open dialog.
        if self.connect.is_none()
            && key.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(key.code, KeyCode::Char('t' | 'T'))
        {
            self.open_tab();
            return Action::None;
        }
        if self.connect.is_none() && key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                KeyCode::Char('w' | 'W') => {
                    self.close_tab();
                    return Action::None;
                }
                KeyCode::Left => {
                    self.cycle_tab(-1);
                    return Action::None;
                }
                KeyCode::Right => {
                    self.cycle_tab(1);
                    return Action::None;
                }
                KeyCode::Char(digit @ '1'..='9') => {
                    self.select_tab(usize::from(digit as u8 - b'1'));
                    return Action::None;
                }
                _ => {}
            }
        }
        if self.approval.is_some() {
            return self.handle_approval_key(key);
        }
        if self.customize_open {
            return self.handle_customize_key(key);
        }
        if self.settings_open {
            return self.handle_settings_key(key);
        }
        if self.skill_form.is_some() {
            return self.handle_skill_form_key(key);
        }
        if self.connect.is_some() {
            return self.handle_connect_key(key);
        }
        // The subagent run viewer is an overlay: it captures scroll and Esc
        // so a live run reads without touching the composer beneath it.
        if self.subagent_view.is_some() {
            return self.handle_viewer_key(key);
        }
        if self.agents_picker.is_some() {
            return self.handle_agents_picker_key(key);
        }
        if self.changelog.is_some() {
            let close = match key.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q' | 'Q') => true,
                // `c` drops the long Changed tail, `x` shows every bullet of
                // every group: the two ways to fit the release in one screen.
                KeyCode::Char('c' | 'C') => {
                    let view = self.changelog.as_mut().expect("view");
                    view.hide_changed = !view.hide_changed;
                    false
                }
                KeyCode::Char('x' | 'X') => {
                    let view = self.changelog.as_mut().expect("view");
                    view.expanded = !view.expanded;
                    false
                }
                KeyCode::Up | KeyCode::Left => {
                    let view = self.changelog.as_mut().expect("view");
                    view.scroll = view.scroll.saturating_sub(1);
                    false
                }
                KeyCode::Down | KeyCode::Right => {
                    let view = self.changelog.as_mut().expect("view");
                    view.scroll = view.scroll.saturating_add(1);
                    false
                }
                KeyCode::PageUp => {
                    let view = self.changelog.as_mut().expect("view");
                    view.scroll = view.scroll.saturating_sub(10);
                    false
                }
                KeyCode::PageDown => {
                    let view = self.changelog.as_mut().expect("view");
                    view.scroll = view.scroll.saturating_add(10);
                    false
                }
                _ => false,
            };
            if close {
                self.close_changelog();
            }
            return Action::None;
        }
        // `/stats` is a view of its own: it takes the keyboard until Esc.
        if self.stats.is_some() {
            return self.handle_stats_key(key);
        }
        if key.code == KeyCode::F(1) {
            self.show_help = !self.show_help;
            self.help_scroll = 0;
            return Action::None;
        }
        if self.show_help {
            match key.code {
                KeyCode::Esc | KeyCode::F(1) => {
                    self.show_help = false;
                    self.help_scroll = 0;
                }
                KeyCode::Up | KeyCode::Left => {
                    self.help_scroll = self.help_scroll.saturating_sub(1)
                }
                KeyCode::Down | KeyCode::Right => {
                    self.help_scroll = self.help_scroll.saturating_add(1)
                }
                KeyCode::Home => self.help_scroll = 0,
                KeyCode::PageUp => self.help_scroll = self.help_scroll.saturating_sub(10),
                KeyCode::PageDown => self.help_scroll = self.help_scroll.saturating_add(10),
                _ => {}
            }
            return Action::None;
        }
        // The saved-session browser is available on the landing screen and
        // inside a conversation. Alt+H closes it without reaching for Esc.
        if key.modifiers.contains(KeyModifiers::ALT) && matches!(key.code, KeyCode::Char('h' | 'H'))
        {
            if self.session_picker.is_some() {
                self.session_picker = None;
            } else {
                self.open_session_picker();
            }
            return Action::None;
        }
        if self.model_picker.is_some() {
            return self.handle_model_picker_key(key);
        }
        if self.session_picker.is_some() {
            return self.handle_session_picker_key(key);
        }
        if self.revert_picker.is_some() {
            return self.handle_revert_picker_key(key);
        }
        if self.timeline_picker.is_some() {
            return self.handle_timeline_picker_key(key);
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('n') => self.new_session(),
                KeyCode::Char('u') => {
                    self.input.clear();
                    self.discard_pasted_images();
                    self.reset_palette();
                }
                KeyCode::Char('w') => {
                    self.input.delete_word();
                    self.reset_palette();
                }
                KeyCode::Char('a' | 'A') => {
                    self.input.select_all();
                    self.reset_palette();
                }
                KeyCode::Char('x' | 'X') => {
                    if let Some(selected) = self.input.selected_text() {
                        let text = selected.to_owned();
                        self.input.delete_selection();
                        self.reset_palette();
                        self.info("Cut selection to clipboard");
                        return Action::CopyClipboard(text);
                    }
                }
                KeyCode::Char('e') => self.input.cursor = self.input.value.len(),
                KeyCode::Char('v' | 'V') => return Action::PasteImage,
                // Windows Terminal swallows Ctrl+V and does its own text-only
                // paste before the key reaches the app, so an image clipboard
                // needs a binding no terminal intercepts: Ctrl+G grabs it.
                KeyCode::Char('g' | 'G') => return Action::PasteImage,
                KeyCode::Char('p' | 'P') => {
                    if self.palette_open() {
                        self.palette_move(true);
                    } else {
                        self.input.set("/");
                        self.reset_palette();
                    }
                }
                // Ctrl+End is the way back from a scrolled-up view: the
                // footer hint names it while rows sit below the viewport.
                KeyCode::End => {
                    self.jump_to_tail();
                }
                KeyCode::Char('r' | 'R') => {
                    // Rename in place: the composer is prefilled with the
                    // command and the current title, so the edit happens where
                    // every other input does. A session the model has not
                    // named yet starts with an empty title.
                    let title = self.session.title.trim();
                    let seed = if title.is_empty() || title.eq_ignore_ascii_case("new session") {
                        String::new()
                    } else {
                        title.to_owned()
                    };
                    self.input.set(format!("/session rename {seed}"));
                    self.reset_palette();
                }
                _ => {}
            }
            return Action::None;
        }

        match key.code {
            KeyCode::Char('v' | 'V')
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && self.input.value.trim().is_empty() =>
            {
                self.toggle_diff_view();
                Action::None
            }
            KeyCode::Enter
                if key
                    .modifiers
                    .intersects(KeyModifiers::ALT | KeyModifiers::SHIFT) =>
            {
                self.input.insert('\n');
                self.reset_palette();
                Action::None
            }
            KeyCode::Enter if self.palette_open() => self.palette_accept(),
            KeyCode::Enter => self.submit(),
            KeyCode::Esc if self.input.selection().is_some() => {
                self.input.clear_selection();
                Action::None
            }
            KeyCode::Esc if self.palette_open() => {
                self.palette_hidden = true;
                Action::None
            }
            KeyCode::Esc if self.is_streaming() => self.stop_streaming(),
            // While a command or tool runs, Esc interrupts instead of doing
            // nothing: a long build cannot hold the turn hostage.
            KeyCode::Esc if self.tools_busy() => self.interrupt_tools(),
            KeyCode::Esc => Action::None,
            KeyCode::BackTab if self.palette_open() => {
                self.palette_move(false);
                Action::None
            }
            KeyCode::Tab if self.palette_open() && key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.palette_move(false);
                Action::None
            }
            KeyCode::BackTab => {
                self.cycle_tools_mode();
                Action::None
            }
            KeyCode::Tab if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.cycle_tools_mode();
                Action::None
            }
            KeyCode::Tab if self.palette_open() => {
                let _ = self.palette_complete();
                Action::None
            }
            KeyCode::Tab => {
                self.mode = self.mode.next();
                self.info(format!(
                    "Mode: {} — Tab again to cycle build · plan · chat",
                    self.mode.label()
                ));
                Action::None
            }
            KeyCode::Backspace => {
                if !self.remove_pasted_image_token() {
                    self.input.backspace();
                }
                self.reset_palette();
                Action::None
            }
            KeyCode::Delete => {
                self.input.delete();
                self.reset_palette();
                Action::None
            }
            KeyCode::Left => {
                self.input.left(key.modifiers.contains(KeyModifiers::SHIFT));
                Action::None
            }
            KeyCode::Right => {
                self.input
                    .right(key.modifiers.contains(KeyModifiers::SHIFT));
                Action::None
            }
            KeyCode::Home => {
                self.input.home(key.modifiers.contains(KeyModifiers::SHIFT));
                Action::None
            }
            KeyCode::End => {
                self.input.end(key.modifiers.contains(KeyModifiers::SHIFT));
                Action::None
            }
            KeyCode::Up if self.palette_open() => {
                self.palette_move(false);
                Action::None
            }
            KeyCode::Down if self.palette_open() => {
                self.palette_move(true);
                Action::None
            }
            KeyCode::Up if self.input.value.contains('\n') => {
                self.input
                    .move_vertical(false, key.modifiers.contains(KeyModifiers::SHIFT));
                Action::None
            }
            KeyCode::Down if self.input.value.contains('\n') => {
                self.input
                    .move_vertical(true, key.modifiers.contains(KeyModifiers::SHIFT));
                Action::None
            }
            KeyCode::Up => {
                self.scroll_up(1);
                Action::None
            }
            KeyCode::Down => {
                self.scroll_down(1);
                Action::None
            }
            KeyCode::PageUp => {
                self.scroll_up(usize::from(self.transcript_height));
                Action::None
            }
            KeyCode::PageDown => {
                self.scroll_down(usize::from(self.transcript_height));
                Action::None
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.input.insert(character);
                self.reset_palette();
                Action::None
            }
            _ => Action::None,
        }
    }

    pub(crate) fn handle_approval_key(&mut self, key: KeyEvent) -> Action {
        match key.code {
            KeyCode::Esc => self.deny_pending_tool(),
            KeyCode::Enter => self.approve_pending_tool(false),
            KeyCode::BackTab => {
                self.tools_mode = ToolsMode::Auto;
                self.info("Permission: yolo — all commands and edits run automatically");
                self.approve_pending_tool(true)
            }
            KeyCode::Tab if key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.tools_mode = ToolsMode::Auto;
                self.info("Permission: yolo — all commands and edits run automatically");
                self.approve_pending_tool(true)
            }
            KeyCode::Char('a' | 'A')
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.approve_pending_tool(true)
            }
            KeyCode::Char('v' | 'V')
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.toggle_diff_view();
                if let Some(approval) = self.approval.as_mut() {
                    approval.scroll = 0;
                }
                Action::None
            }
            KeyCode::Up => {
                if let Some(approval) = self.approval.as_mut() {
                    approval.scroll = approval.scroll.saturating_sub(1);
                }
                Action::None
            }
            KeyCode::Down => {
                if let Some(approval) = self.approval.as_mut() {
                    approval.scroll = approval.scroll.saturating_add(1);
                }
                Action::None
            }
            KeyCode::PageUp => {
                if let Some(approval) = self.approval.as_mut() {
                    let page = usize::from(approval.page_height.max(1));
                    approval.scroll = approval.scroll.saturating_sub(page);
                }
                Action::None
            }
            KeyCode::PageDown => {
                if let Some(approval) = self.approval.as_mut() {
                    let page = usize::from(approval.page_height.max(1));
                    approval.scroll = approval.scroll.saturating_add(page);
                }
                Action::None
            }
            KeyCode::Home => {
                if let Some(approval) = self.approval.as_mut() {
                    approval.scroll = 0;
                }
                Action::None
            }
            KeyCode::End => {
                if let Some(approval) = self.approval.as_mut() {
                    approval.scroll = usize::MAX;
                }
                Action::None
            }
            _ => Action::None,
        }
    }

    /// Close the changelog popup and note the version as read, so the next
    /// start on this build stays quiet.
    pub(crate) fn close_changelog(&mut self) {
        self.changelog = None;
        let version = crate::update::current_version();
        if let Err(error) = config::save_last_seen_version(&self.config_path, version) {
            self.error(format!("Could not save the version: {error:#}"));
        }
    }

    /// Switch every visible diff between unified and side-by-side.
    pub(crate) fn toggle_diff_view(&mut self) {
        self.diff_sides = !self.diff_sides;
        for report in self.changes.values_mut() {
            report.side_by_side = self.diff_sides;
        }
        if let Err(error) = config::save_diff_sides(&self.config_path, self.diff_sides) {
            self.error(format!("Could not save the diff view: {error:#}"));
        }
    }

    pub(crate) fn cycle_tools_mode(&mut self) {
        self.tools_mode = self.tools_mode.next_permission();
        self.persist_permission();
        self.info(format!(
            "Permission: {} — Shift+Tab again to cycle on · yolo · ask",
            self.tools_mode.label()
        ));
    }

    pub(crate) fn approve_pending_tool(&mut self, always: bool) -> Action {
        self.approval = None;
        let Some(call) = self.pending_tools.pop_front() else {
            return Action::None;
        };
        if always {
            self.approved_tools.insert(call.function.name.clone());
        }
        self.start_and_advance(call)
    }

    pub(crate) fn deny_pending_tool(&mut self) -> Action {
        self.approval = None;
        let Some(call) = self.pending_tools.pop_front() else {
            return Action::None;
        };
        self.record_tool_result(
            call.id,
            "The user denied this tool call. Do not retry it without asking.",
        );
        self.follow_tail = true;
        self.save_session();
        self.advance_tools()
    }

    /// Track one approved delegate: subagent runs stream in parallel and are
    /// NOT the sequential `running_tool`, so the queue keeps advancing.
    fn begin_delegate(&mut self, call: ToolCall) {
        self.running_delegates.push(RunningTool {
            existed: false,
            before: None,
            targets: Vec::new(),
            call: call.clone(),
            started: Instant::now(),
        });
    }

    /// Start `call`, then keep draining auto-approved delegate calls so
    /// several subagents stack up instead of waiting on each other.
    fn start_and_advance(&mut self, call: ToolCall) -> Action {
        // Change previews and the before-state resolve against this tab's
        // own working directory.
        let root = self.working_dir.clone();
        tools::scoped_workspace(&root, || self.start_and_advance_in_tab(call))
    }

    fn start_and_advance_in_tab(&mut self, call: ToolCall) -> Action {
        let is_delegate = call.function.name == "delegate";
        if is_delegate {
            self.begin_delegate(call.clone());
        } else {
            let preview = tools::change_preview(&call);
            self.running_tool = Some(RunningTool {
                existed: tools::target_existed(&call),
                before: preview.before,
                targets: tools::edit_targets(&call),
                call: call.clone(),
                started: Instant::now(),
            });
        }
        self.follow_tail = true;
        let mut calls = vec![call];
        // Drain every already-approved delegate behind it: several approved
        // subagents run at once, and the first non-delegate stops the drain.
        loop {
            if self.is_streaming() || self.approval.is_some() || self.running_tool.is_some() {
                break;
            }
            let Some(next) = self.pending_tools.front().cloned() else {
                break;
            };
            if self.mode.denied(&next.function.name) {
                self.pending_tools.pop_front();
                let id = next.id.clone();
                self.record_tool_result(
                    id,
                    format!(
                        "This tool call was blocked: {} mode only proposes work. Switch to build \
                         mode (Tab) to let changes run.",
                        self.mode.label()
                    ),
                );
                self.save_session();
                continue;
            }
            if self.tools_mode.needs_approval(&next, &self.approved_tools) {
                break;
            }
            if next.function.name != "delegate" {
                // The sequential machinery runs one non-delegate at a time.
                break;
            }
            self.pending_tools.pop_front();
            self.begin_delegate(next.clone());
            calls.push(next);
        }
        if calls.len() == 1 {
            let call = calls.remove(0);
            return Action::RunTool { call };
        }
        Action::RunTools { calls }
    }

    pub(crate) fn advance_tools(&mut self) -> Action {
        // Approval rules and change previews resolve against this tab's own
        // working directory.
        let root = self.working_dir.clone();
        tools::scoped_workspace(&root, || self.advance_tools_in_tab())
    }

    fn advance_tools_in_tab(&mut self) -> Action {
        if self.is_streaming() || self.approval.is_some() || self.running_tool.is_some() {
            return Action::None;
        }
        let Some(call) = self.pending_tools.front().cloned() else {
            // The turn continues only when nothing runs anymore: parallel
            // subagents keep the conversation waiting for their results.
            if self.running_delegates.is_empty() {
                // A message queued while the agents ran joins the
                // conversation here, before the continuation sends it
                // together with their results.
                let queued = self.flush_queued_message();
                // Finished subagents report after the tool results, so the
                // model sees what happened in the same continuation.
                let reported = self.flush_parked_messages();
                if queued || reported {
                    return self.begin_turn();
                }
                return self.continue_after_tools();
            }
            return Action::None;
        };
        if self.mode.denied(&call.function.name) {
            self.pending_tools.pop_front();
            self.record_tool_result(
                call.id,
                format!(
                    "This tool call was blocked: {} mode only proposes work. Switch to build \
                     mode (Tab) to let changes run.",
                    self.mode.label()
                ),
            );
            self.follow_tail = true;
            self.save_session();
            return self.advance_tools();
        }
        if self.tools_mode.needs_approval(&call, &self.approved_tools) {
            let change = tools::change_preview(&call);
            // The approval panel is a stop: ring and toast so a step away from
            // the window does not turn into a stalled turn.
            crate::notify::approval_needed(self, &call.function.name);
            self.approval = Some(ToolApproval {
                call,
                note: change.note,
                diffs: change.diffs,
                scroll: 0,
                page_height: 0,
                popup_area: std::cell::Cell::new(ratatui::layout::Rect::default()),
            });
            self.follow_tail = true;
            return Action::None;
        }
        self.pending_tools.pop_front();
        self.start_and_advance(call)
    }

    /// A message queued while subagents still ran: it joins the conversation
    /// here, so the continuation sends it together with their results. True
    /// when a queued message was flushed.
    pub(crate) fn flush_queued_message(&mut self) -> bool {
        let Some(value) = self.queued_message.take() else {
            return false;
        };
        let mut message = Message::new(Role::User, value);
        message.images = std::mem::take(&mut self.queued_images);
        self.session.messages.push(message);
        self.follow_tail = true;
        self.save_session();
        true
    }

    pub(crate) fn continue_after_tools(&mut self) -> Action {
        if !self
            .session
            .messages
            .last()
            .is_some_and(|message| message.role == Role::Tool)
        {
            return Action::None;
        }
        self.begin_turn()
    }
}
