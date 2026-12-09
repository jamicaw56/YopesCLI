//! Built-in music player backed by `yt-dlp` and `rodio`.
//!
//! Enabled via `/settings` (`music: on`) or `/set music on`. Audio output is
//! opened lazily on a dedicated thread only when the user actually plays a
//! track, and `yt-dlp` fetches run in the background so the TUI never blocks.

use std::{
    collections::VecDeque,
    fs::File,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

static FETCH_SEQ: AtomicU64 = AtomicU64::new(1);

/// Check whether `yt-dlp` is reachable on `PATH` without spawning a subprocess
/// on the UI thread (PyInstaller builds of `yt-dlp.exe` can stall for seconds
/// or hang on Windows when invoked synchronously).
pub(crate) fn yt_dlp_available() -> bool {
    if cfg!(test) {
        return true;
    }
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    let names: &[&str] = if cfg!(windows) {
        &["yt-dlp.exe", "yt-dlp.cmd", "yt-dlp.bat", "yt-dlp"]
    } else {
        &["yt-dlp"]
    };
    std::env::split_paths(&path_var).any(|dir| names.iter().any(|name| dir.join(name).is_file()))
}

#[derive(Debug, Clone)]
pub(crate) struct Track {
    pub title: String,
    pub path: PathBuf,
    pub duration_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PlaybackState {
    Idle,
    Loading(String),
    Playing,
    Paused,
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MusicButton {
    TogglePause,
    Stop,
    Next,
    VolDown,
    VolUp,
    Close,
}

enum AudioCmd {
    Play(PathBuf, f32),
    TogglePause,
    Stop,
    SetVolume(f32),
}

pub(crate) enum MusicEvent {
    Fetched(Track),
    FetchError(String),
    TrackFinished,
    AudioError(String),
}

pub(crate) struct MusicPlayer {
    pub open: bool,
    pub focused: bool,
    pub input: String,
    pub state: PlaybackState,
    pub current: Option<Track>,
    pub queue: VecDeque<String>,
    pub volume: f32,
    started_at: Option<Instant>,
    elapsed_before_pause: Duration,
    audio_tx: Option<mpsc::Sender<AudioCmd>>,
    event_tx: mpsc::Sender<MusicEvent>,
    event_rx: mpsc::Receiver<MusicEvent>,
    /// Last rendered sidebar rect `(x, y, width, height)` for mouse clicks.
    pub area: Option<(u16, u16, u16, u16)>,
    /// Clickable control buttons `(y, x_start, x_end, button)`.
    pub button_hits: Vec<(u16, u16, u16, MusicButton)>,
}

impl Default for MusicPlayer {
    fn default() -> Self {
        let (event_tx, event_rx) = mpsc::channel();
        Self {
            open: false,
            focused: false,
            input: String::new(),
            state: PlaybackState::Idle,
            current: None,
            queue: VecDeque::new(),
            volume: 0.8,
            started_at: None,
            elapsed_before_pause: Duration::ZERO,
            audio_tx: None,
            event_tx,
            event_rx,
            area: None,
            button_hits: Vec::new(),
        }
    }
}

impl MusicPlayer {
    /// Whether the player is actively loading or playing (needs periodic ticks).
    pub(crate) fn is_active(&self) -> bool {
        matches!(
            self.state,
            PlaybackState::Playing | PlaybackState::Loading(_)
        )
    }

    /// Elapsed playback time for the current track.
    pub(crate) fn elapsed(&self) -> Duration {
        match self.state {
            PlaybackState::Playing => {
                let running = self
                    .started_at
                    .map(|start| start.elapsed())
                    .unwrap_or(Duration::ZERO);
                self.elapsed_before_pause + running
            }
            PlaybackState::Paused => self.elapsed_before_pause,
            _ => Duration::ZERO,
        }
    }

    /// Custom Material-Symbols-inspired 3-row half-block icon for the current
    /// playback state (`graphic_eq`, `pause`, `music_note`, `hourglass_top`, `error`).
    pub(crate) fn material_icon(&self, step: usize) -> [&'static str; 3] {
        match self.state {
            PlaybackState::Playing => match (step / 2) % 4 {
                0 => [" ▄ ▄ ", " █ █ ", "▄█▄█▄"],
                1 => [" ▀ █ ", " █ █ ", "█▀█▀█"],
                2 => [" █ ▄ ", " █ █ ", "▄█▀█▄"],
                _ => [" ▄ ▀ ", " █ █ ", "█▄█▄█"],
            },
            PlaybackState::Paused => ["██ ██", "██ ██", "██ ██"],
            PlaybackState::Loading(_) => match (step / 3) % 2 {
                0 => ["▀███▀", " ▀█▀ ", "▄███▄"],
                _ => ["▀███▀", " ▄█▄ ", "▄███▄"],
            },
            PlaybackState::Error(_) => [" ▄█▄ ", " ███ ", " ▀▄▀ "],
            PlaybackState::Idle => ["  ██▀", "  █  ", "▄██  "],
        }
    }

    /// Name of the active Material Symbol icon (shown in the header badge).
    pub(crate) fn status_label(&self) -> &'static str {
        match self.state {
            PlaybackState::Playing => "playing",
            PlaybackState::Paused => "paused",
            PlaybackState::Loading(_) => "loading",
            PlaybackState::Error(_) => "error",
            PlaybackState::Idle => "idle",
        }
    }

    /// Play a query/URL immediately if idle, otherwise push it onto the queue.
    pub(crate) fn play_or_queue(&mut self, query: String) {
        let query = query.trim().to_owned();
        if query.is_empty() {
            return;
        }
        if matches!(
            self.state,
            PlaybackState::Playing | PlaybackState::Paused | PlaybackState::Loading(_)
        ) {
            self.queue.push_back(query);
        } else {
            self.start_fetch(query);
        }
    }

    fn start_fetch(&mut self, query: String) {
        self.state = PlaybackState::Loading(query.clone());
        self.started_at = None;
        self.elapsed_before_pause = Duration::ZERO;
        let tx = self.event_tx.clone();
        thread::spawn(move || fetch_with_yt_dlp(query, tx));
    }

    /// Toggle between playing and paused.
    pub(crate) fn toggle_pause(&mut self) {
        match self.state {
            PlaybackState::Playing => {
                self.elapsed_before_pause = self.elapsed();
                self.started_at = None;
                self.state = PlaybackState::Paused;
                self.send_audio(AudioCmd::TogglePause);
            }
            PlaybackState::Paused => {
                self.started_at = Some(Instant::now());
                self.state = PlaybackState::Playing;
                self.send_audio(AudioCmd::TogglePause);
            }
            _ => {}
        }
    }

    /// Stop playback and clear the current track.
    pub(crate) fn stop(&mut self) {
        self.stop_audio_only();
        self.current = None;
        self.state = PlaybackState::Idle;
    }

    fn stop_audio_only(&mut self) {
        self.started_at = None;
        self.elapsed_before_pause = Duration::ZERO;
        if let Some(tx) = &self.audio_tx {
            let _ = tx.send(AudioCmd::Stop);
        }
    }

    /// Skip to the next queued track, or stop if the queue is empty.
    pub(crate) fn next(&mut self) {
        if let Some(next_query) = self.queue.pop_front() {
            self.stop_audio_only();
            self.start_fetch(next_query);
        } else {
            self.stop();
        }
    }

    pub(crate) fn volume_up(&mut self) {
        self.volume = (self.volume + 0.1).min(1.0);
        self.send_audio(AudioCmd::SetVolume(self.volume));
    }

    pub(crate) fn volume_down(&mut self) {
        self.volume = (self.volume - 0.1).max(0.0);
        self.send_audio(AudioCmd::SetVolume(self.volume));
    }

    fn send_audio(&mut self, cmd: AudioCmd) {
        if self.audio_tx.is_none() {
            self.audio_tx = Some(spawn_audio_thread(self.event_tx.clone()));
        }
        if let Some(tx) = &self.audio_tx {
            let _ = tx.send(cmd);
        }
    }

    /// Drain background events from `yt-dlp` and the audio thread.
    /// Returns `true` when any visible state changed.
    pub(crate) fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.event_rx.try_recv() {
            changed = true;
            match event {
                MusicEvent::Fetched(track) => {
                    let path = track.path.clone();
                    let vol = self.volume;
                    self.current = Some(track);
                    self.elapsed_before_pause = Duration::ZERO;
                    self.started_at = Some(Instant::now());
                    self.state = PlaybackState::Playing;
                    self.send_audio(AudioCmd::Play(path, vol));
                }
                MusicEvent::FetchError(msg) => {
                    self.state = PlaybackState::Error(msg);
                    self.started_at = None;
                }
                MusicEvent::TrackFinished => {
                    if let Some(next_query) = self.queue.pop_front() {
                        self.start_fetch(next_query);
                    } else {
                        self.state = PlaybackState::Idle;
                        self.started_at = None;
                        self.elapsed_before_pause = Duration::ZERO;
                    }
                }
                MusicEvent::AudioError(msg) => {
                    self.state = PlaybackState::Error(msg);
                    self.started_at = None;
                }
            }
        }
        changed
    }
}

fn spawn_audio_thread(event_tx: mpsc::Sender<MusicEvent>) -> mpsc::Sender<AudioCmd> {
    let (cmd_tx, cmd_rx) = mpsc::channel::<AudioCmd>();
    thread::spawn(move || {
        let Ok(stream) = rodio::OutputStreamBuilder::open_default_stream() else {
            let _ = event_tx.send(MusicEvent::AudioError(
                "No audio output device available.".to_owned(),
            ));
            return;
        };
        let mut sink: Option<rodio::Sink> = None;
        let mut was_playing = false;

        loop {
            // Only a deck with something queued needs the poll: an idle player
            // sleeps on the channel instead of waking every 150 ms for a
            // silence check that cannot fire.
            let received = if was_playing {
                cmd_rx.recv_timeout(Duration::from_millis(150))
            } else {
                cmd_rx
                    .recv()
                    .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
            };
            match received {
                Ok(AudioCmd::Play(path, volume)) => {
                    if let Some(old) = sink.take() {
                        old.stop();
                    }
                    let file = match File::open(&path) {
                        Ok(file) => file,
                        Err(err) => {
                            let _ = event_tx.send(MusicEvent::AudioError(format!(
                                "Could not open audio: {err}"
                            )));
                            was_playing = false;
                            continue;
                        }
                    };
                    let decode_result = std::panic::catch_unwind(|| rodio::Decoder::try_from(file));
                    let source = match decode_result {
                        Ok(Ok(src)) => src,
                        Ok(Err(err)) => {
                            let _ = event_tx.send(MusicEvent::AudioError(format!(
                                "Unsupported audio format: {err}"
                            )));
                            was_playing = false;
                            continue;
                        }
                        Err(_) => {
                            let _ = event_tx.send(MusicEvent::AudioError(
                                "Audio decoder panicked on this file.".to_owned(),
                            ));
                            was_playing = false;
                            continue;
                        }
                    };
                    let new_sink = rodio::Sink::connect_new(stream.mixer());
                    new_sink.set_volume(volume);
                    new_sink.append(source);
                    sink = Some(new_sink);
                    was_playing = true;
                }
                Ok(AudioCmd::TogglePause) => {
                    if let Some(active) = &sink {
                        if active.is_paused() {
                            active.play();
                        } else {
                            active.pause();
                        }
                    }
                }
                Ok(AudioCmd::Stop) => {
                    if let Some(old) = sink.take() {
                        old.stop();
                    }
                    was_playing = false;
                }
                Ok(AudioCmd::SetVolume(vol)) => {
                    if let Some(active) = &sink {
                        active.set_volume(vol);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if was_playing && sink.as_ref().is_none_or(rodio::Sink::empty) {
                        was_playing = false;
                        sink = None;
                        let _ = event_tx.send(MusicEvent::TrackFinished);
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    cmd_tx
}

fn fetch_with_yt_dlp(query: String, tx: mpsc::Sender<MusicEvent>) {
    let dir = std::env::temp_dir().join("yopes-music");
    if let Err(err) = std::fs::create_dir_all(&dir) {
        let _ = tx.send(MusicEvent::FetchError(format!(
            "Could not create temp dir: {err}"
        )));
        return;
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let seq = FETCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let template = dir.join(format!("track_{stamp}_{seq}.%(ext)s"));

    let target = if query.starts_with("http://") || query.starts_with("https://") {
        query.clone()
    } else if query.starts_with("spotify:")
        || query.contains("spotify.com")
        || query.contains("soundcloud.com")
    {
        query.clone()
    } else {
        format!("ytsearch1:{query}")
    };

    let output = Command::new("yt-dlp")
        .stdin(Stdio::null())
        .args([
            "--no-playlist",
            "--no-warnings",
            "-f",
            "bestaudio[ext=m4a]/bestaudio[ext=mp3]/bestaudio[ext=ogg]/bestaudio",
            "--print",
            "after_move:%(title)s\t%(duration)s\t%(filepath)s",
            "-o",
        ])
        .arg(&template)
        .arg(&target)
        .output();

    let output = match output {
        Ok(out) => out,
        Err(err) => {
            let _ = tx.send(MusicEvent::FetchError(format!(
                "Failed to run yt-dlp: {err}"
            )));
            return;
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first_line = stderr
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("yt-dlp failed");
        let _ = tx.send(MusicEvent::FetchError(first_line.trim().to_owned()));
        return;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let Some(line) = stdout.lines().rev().find(|l| l.contains('\t')) else {
        let _ = tx.send(MusicEvent::FetchError(
            "yt-dlp returned no track metadata.".to_owned(),
        ));
        return;
    };

    let mut parts = line.splitn(3, '\t');
    let title = parts.next().unwrap_or("Unknown").trim().to_owned();
    let duration_secs = parts
        .next()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .map(|d| d.round().max(0.0) as u64);
    let filepath = parts.next().unwrap_or("").trim();
    if filepath.is_empty() {
        let _ = tx.send(MusicEvent::FetchError(
            "yt-dlp did not produce an audio file.".to_owned(),
        ));
        return;
    }

    let _ = tx.send(MusicEvent::Fetched(Track {
        title,
        path: PathBuf::from(filepath),
        duration_secs,
    }));
}

/// Format seconds as `M:SS`.
pub(crate) fn format_mm_ss(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_mm_ss_pads_seconds() {
        assert_eq!(format_mm_ss(0), "0:00");
        assert_eq!(format_mm_ss(5), "0:05");
        assert_eq!(format_mm_ss(125), "2:05");
    }

    #[test]
    fn volume_clamps_to_unit_interval() {
        let mut player = MusicPlayer::default();
        for _ in 0..20 {
            player.volume_up();
        }
        assert!((player.volume - 1.0).abs() < 1e-5);
        for _ in 0..20 {
            player.volume_down();
        }
        assert!(player.volume.abs() < 1e-5);
    }

    #[test]
    fn material_icon_has_three_rows_for_every_state() {
        let mut player = MusicPlayer::default();
        assert_eq!(player.material_icon(0).len(), 3);
        player.state = PlaybackState::Playing;
        assert_eq!(player.material_icon(1).len(), 3);
        player.state = PlaybackState::Paused;
        assert_eq!(player.material_icon(2).len(), 3);
        player.state = PlaybackState::Loading("test".into());
        assert_eq!(player.material_icon(3).len(), 3);
        player.state = PlaybackState::Error("oops".into());
        assert_eq!(player.material_icon(4).len(), 3);
    }
}
