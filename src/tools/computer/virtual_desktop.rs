//! `virtual`: a virtual desktop in a window the agent and the user can watch.
//!
//! A call with `virtual` does not touch the real desktop at all. The first one
//! starts a host process that creates a Win32 desktop of its own
//! (`CreateDesktop`), opens a viewer window on the user's desktop titled
//! `Yopes Virtual Desktop`, and from then on keeps that window showing what is
//! on the virtual desktop: every visible window there, composited in z-order.
//! Programs the call launches start on the virtual desktop, so their windows
//! are born inside the viewer and never appear on the real one.
//!
//! The viewer is also an input surface: a click in it is posted to the window
//! under the point, so the person at the keyboard can take over and drive the
//! virtual desktop by hand while the agent watches the same pixels.
//!
//! Requests travel as small JSON files: the CLI writes `in/<id>.json`, the
//! host answers in `out/<id>.json`. That keeps the two processes independent —
//! the viewer keeps running (and keeps painting) between calls, so the user can
//! watch a program that is still starting up, and a call that only looks costs
//! one round trip.
//!
//! What renders and what does not: the virtual desktop is a real desktop in a
//! real session, so plain Win32 windows (Notepad, WinForms, most test harnesses)
//! paint and capture perfectly. Windows that draw themselves through DWM's
//! compositor (Chromium/Electron, UWP) only composite while their desktop is
//! the active one, so they show up as a labelled placeholder in the viewer and
//! as a flat frame in the capture; drive those on the real desktop or with a
//! `window` target instead. The result says which windows were found, with
//! their class, so the model can tell.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Context;
use serde::Deserialize;
use serde_json::{Value, json};

use super::window::HELPERS;
use super::{ComputerUseArgs, Region, Step, ps_quote, truncate_output};

/// The title of the viewer window on the user's desktop.
pub(super) const VIEWER_TITLE: &str = "Yopes Virtual Desktop";
/// The Win32 desktop the programs of a virtual call run on.
const DESKTOP: &str = "YopesVirtual";
/// The size of the virtual desktop, in its own pixels.
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
/// The most programs one call may launch.
pub(super) const MAX_LAUNCH: usize = 8;
/// The longest command line one `launch` entry may carry.
pub(super) const MAX_LAUNCH_CHARS: usize = 512;
/// How long the host gets to come up: it compiles its C# and creates a desktop.
const START_LIMIT: Duration = Duration::from_secs(40);
/// How long one request may take. A `steps` request carries the call's waits,
/// so it gets its own, larger, budget.
const ASK_LIMIT: Duration = Duration::from_secs(30);
const STEPS_LIMIT: Duration = Duration::from_secs(150);

/// One window on the virtual desktop, in virtual pixels.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub(super) struct VirtualWindow {
    pub handle: i64,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default, rename = "class")]
    pub class_name: String,
}

/// One captured frame of the virtual desktop.
pub(super) struct Frame {
    pub path: PathBuf,
    pub origin: (i32, i32),
    pub size: (u32, u32),
    pub windows: Vec<VirtualWindow>,
    pub pointer: Option<(i32, i32)>,
    /// How the frame was cropped out of the desktop, for the report.
    pub cropped: bool,
}

/// Everything one virtual call does: bring the desktop up, launch the programs
/// the call names, capture before, run the steps, capture after, and report in
/// the same shape the other modes report, so the model reads them the same way.
pub(super) fn run(intent: &str, args: &ComputerUseArgs, settle: u64) -> anyhow::Result<String> {
    if args.close {
        return close();
    }
    let session = ensure()?;
    let desktop = format!("{DESKTOP}-{}", session.pid);

    let mut launched = Vec::with_capacity(args.launch.len());
    for command in &args.launch {
        launch(&session, command)?;
        launched.push(command.as_str());
    }
    // A program needs a moment before it has a window; the first capture is
    // what tells the model where that window landed, so wait for it here.
    if !launched.is_empty() {
        std::thread::sleep(Duration::from_millis(
            settle.max(1_200).min(super::MAX_WAIT_MS),
        ));
    }

    let before = capture(&session, args.region)?;
    let mut typed_into = String::new();
    if !args.actions.is_empty() {
        let (_, typed) = steps(&session, &args.actions)?;
        typed_into = typed;
        if settle > 0 {
            std::thread::sleep(Duration::from_millis(settle));
        }
    }
    let after = capture(&session, args.region)?;

    let mut report = String::new();
    report.push_str("Action: ");
    report.push_str(if intent.is_empty() {
        "(no description)"
    } else {
        intent
    });
    report.push('\n');
    if !launched.is_empty() {
        report.push_str("Launched: ");
        report.push_str(&launched.join("; "));
        report.push('\n');
    }
    report.push_str("Actions run: ");
    report.push_str(&if args.actions.is_empty() {
        "none".to_owned()
    } else {
        args.actions
            .iter()
            .map(super::describe)
            .collect::<Vec<_>>()
            .join("; ")
    });
    report.push('\n');
    report.push_str(&format!(
        "Mode: virtual — everything ran on its own `{desktop}` desktop inside the `{VIEWER_TITLE}` \
         window; your desktop, pointer and focus were not touched\n"
    ));
    if !typed_into.is_empty() {
        report.push_str(&format!("Typed into: `{typed_into}`\n"));
    }
    report.push_str(&format!(
        "Virtual desktop: {}x{} virtual pixels, viewer window `{VIEWER_TITLE}`\n",
        session.width, session.height
    ));
    report.push_str(&frame_lines(&before));
    report.push_str(&windows_line(&before));
    match (before.pointer, after.pointer) {
        (Some((x, y)), Some((moved_x, moved_y))) if (x, y) != (moved_x, moved_y) => {
            report.push_str(&format!(
                "Pointer: virtual ({x}, {y}), then ({moved_x}, {moved_y}) after the actions\n"
            ));
        }
        (Some((x, y)), _) => report.push_str(&format!("Pointer: virtual ({x}, {y})\n")),
        _ => {}
    }
    report.push_str("After: ");
    report.push_str(&after.path.display().to_string());
    Ok(truncate_output(report))
}

/// The geometry lines of a virtual frame: where the frame sits in virtual
/// pixels and how big the desktop is, so a pixel in the image maps back to the
/// coordinate the next step aims at.
fn frame_lines(frame: &Frame) -> String {
    let mut text = format!(
        "Frame: ({}, {}) {}x{} virtual pixels\n",
        frame.origin.0, frame.origin.1, frame.size.0, frame.size.1
    );
    if frame.cropped {
        text.push_str(
            "The frame is a crop of the virtual desktop: add its origin to a pixel to aim.\n",
        );
    }
    text
}

/// The windows on the virtual desktop, one line, in z-order (top first).
fn windows_line(frame: &Frame) -> String {
    if frame.windows.is_empty() {
        return format!(
            "Windows: none yet — pass `launch` to start a program on the virtual desktop\n"
        );
    }
    let mut text = format!("Windows: {}", frame.windows.len());
    for window in &frame.windows {
        let title = if window.title.trim().is_empty() {
            "(untitled)".to_owned()
        } else {
            window.title.clone()
        };
        text.push_str(&format!(
            " — `{title}` ({}, {}x{} at ({}, {}))",
            if window.class_name.is_empty() {
                "no class"
            } else {
                window.class_name.as_str()
            },
            window.width,
            window.height,
            window.x,
            window.y
        ));
    }
    text.push('\n');
    text
}

/// The host's own files: one directory, shared by every call, so the viewer
/// survives between calls instead of being torn down and repainted.
fn root() -> PathBuf {
    crate::temp::temp_root().join("yopes-virtual")
}

fn session_path() -> PathBuf {
    root().join("session")
}

fn failed_path() -> PathBuf {
    root().join("failed")
}

fn inbox() -> PathBuf {
    root().join("in")
}

fn outbox() -> PathBuf {
    root().join("out")
}

fn host_script_path() -> PathBuf {
    root().join("host.ps1")
}

/// The pid, width and height the host wrote when its desktop was ready.
struct Session {
    pid: u32,
    width: u32,
    height: u32,
}

fn read_session() -> Option<Session> {
    let text = std::fs::read_to_string(session_path()).ok()?;
    let mut parts = text.split_whitespace();
    Some(Session {
        pid: parts.next()?.parse().ok()?,
        width: parts.next()?.parse().ok()?,
        height: parts.next()?.parse().ok()?,
    })
}

/// Bring the virtual desktop up, or reuse the one a previous call left running
/// with its windows still open.
fn ensure() -> anyhow::Result<Session> {
    std::fs::create_dir_all(root())?;
    if let Some(session) = read_session() {
        // A viewer left over from the last call answers at once; one whose
        // process died leaves its session file behind and is replaced.
        if ask_quietly(&session, &json!({"op": "ping"}), Duration::from_secs(5)).is_some() {
            return Ok(session);
        }
        stop_process(session.pid);
        let _ = std::fs::remove_file(session_path());
    }
    start()
}

/// Start the host and wait for it to report its desktop ready.
fn start() -> anyhow::Result<Session> {
    let _ = std::fs::remove_file(failed_path());
    let _ = std::fs::remove_file(session_path());
    for directory in [inbox(), outbox()] {
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory)?;
    }
    let script = host_script_path();
    std::fs::create_dir_all(root())?;
    // A byte-order mark, because Windows PowerShell reads a script without one
    // as ANSI and mangles any non-ASCII path in it.
    std::fs::write(&script, format!("\u{feff}{}", host_script()))
        .with_context(|| format!("writing {}", script.display()))?;
    // A separate process, so the viewer keeps painting while the CLI is busy
    // with a model call, and the desktop outlives one tool call. Its output is
    // kept beside it: a host that dies on a C# or PowerShell error says why
    // there, instead of only timing out here.
    let log_path = root().join("host.log");
    let log = std::fs::File::create(&log_path).context("opening the host log")?;
    let log_error = log.try_clone().context("sharing the host log")?;
    std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-STA",
            "-WindowStyle",
            "Hidden",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            &script.display().to_string(),
        ])
        .stdout(std::process::Stdio::from(log))
        .stderr(std::process::Stdio::from(log_error))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .context("starting the virtual desktop host")?;

    let started = Instant::now();
    loop {
        if let Some(text) = std::fs::read_to_string(failed_path())
            .ok()
            .filter(|text| !text.trim().is_empty())
        {
            anyhow::bail!("the virtual desktop could not start: {}", text.trim());
        }
        if let Some(session) = read_session() {
            // The desktop exists; a ping proves the message loop is running
            // before the call starts launching anything into it.
            if ask_quietly(&session, &json!({"op": "ping"}), Duration::from_secs(10)).is_some() {
                return Ok(session);
            }
        }
        if started.elapsed() > START_LIMIT {
            let mut message = format!(
                "the virtual desktop did not come up within {} s",
                START_LIMIT.as_secs()
            );
            if let Ok(log) = std::fs::read_to_string(&log_path) {
                let lines: Vec<&str> = log
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect();
                if !lines.is_empty() {
                    message.push_str(&format!(
                        ": {}",
                        lines[lines.len().saturating_sub(6)..].join(" | ")
                    ));
                }
            }
            anyhow::bail!("{message}");
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}

/// Ask the host one question and hand back its answer. A refusal from the host
/// becomes the call's error, carrying the host's own message.
fn ask(session: &Session, request: &Value, limit: Duration) -> anyhow::Result<Value> {
    ask_quietly(session, request, limit).ok_or_else(|| {
        anyhow::anyhow!(
            "the virtual desktop stopped answering; its window may have been closed — call again \
             with `virtual` to start a new one"
        )
    })?
}

fn ask_quietly(
    session: &Session,
    request: &Value,
    limit: Duration,
) -> Option<anyhow::Result<Value>> {
    let id = request_id();
    let request_path = inbox().join(format!("{id}.json"));
    let reply_path = outbox().join(format!("{id}.json"));
    std::fs::write(&request_path, serde_json::to_vec(request).ok()?).ok()?;
    let started = Instant::now();
    loop {
        if let Ok(text) = std::fs::read_to_string(&reply_path) {
            let _ = std::fs::remove_file(&reply_path);
            let value: Value = match serde_json::from_str(&text) {
                Ok(value) => value,
                Err(error) => {
                    return Some(Err(anyhow::anyhow!(
                        "the virtual desktop answered unreadably: {error}: {text}"
                    )));
                }
            };
            if value.get("ok").and_then(Value::as_bool) == Some(false) {
                let message = value
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("the virtual desktop refused the request");
                return Some(Err(anyhow::anyhow!("{message}")));
            }
            return Some(Ok(value));
        }
        if started.elapsed() > limit {
            let _ = std::fs::remove_file(&request_path);
            return None;
        }
        // A host that closed, or a different host that started since, is not
        // going to answer this request: fail rather than wait out the limit.
        if started.elapsed() > Duration::from_secs(1) {
            let current = read_session();
            if current.as_ref().map(|current| current.pid) != Some(session.pid) {
                let _ = std::fs::remove_file(&request_path);
                return None;
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// A request id that sorts in arrival order, so the host runs the call's
/// requests in the order they were written even when two land together.
fn request_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    format!("{nanos:020}-{:03}", COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// Start one program on the virtual desktop.
fn launch(session: &Session, command: &str) -> anyhow::Result<()> {
    let reply = ask(
        session,
        &json!({"op": "launch", "command": command}),
        ASK_LIMIT,
    )?;
    let pid = reply.get("pid").and_then(Value::as_i64).unwrap_or(0);
    if pid == 0 {
        anyhow::bail!("`{command}` started but the virtual desktop did not report its pid");
    }
    Ok(())
}

/// Post the call's steps to the virtual desktop, in order. The answer names the
/// control the typing went to, so a step that typed into nothing can be seen
/// instead of guessed at.
fn steps(session: &Session, steps: &[Step]) -> anyhow::Result<(Option<(i32, i32)>, String)> {
    let reply = ask(
        session,
        &json!({"op": "steps", "steps": steps}),
        STEPS_LIMIT,
    )?;
    let typed = reply
        .get("typed")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    Ok((pointer_of(&reply), typed))
}

/// Capture the virtual desktop, or a crop of it, to a PNG.
fn capture(session: &Session, region: Option<Region>) -> anyhow::Result<Frame> {
    let path = crate::temp::unique_path("yopes-virtual", "png");
    let request = match region {
        Some(region) => json!({
            "op": "capture",
            "file": path.display().to_string(),
            "region": {"x": region.x, "y": region.y, "width": region.width, "height": region.height},
        }),
        None => json!({"op": "capture", "file": path.display().to_string()}),
    };
    let reply = ask(session, &request, ASK_LIMIT)?;
    if !path.is_file() {
        anyhow::bail!(
            "the virtual desktop did not write a capture to {}",
            path.display()
        );
    }
    let windows: Vec<VirtualWindow> = reply
        .get("windows")
        .cloned()
        .map(|value| serde_json::from_value(value).unwrap_or_default())
        .unwrap_or_default();
    let (origin, size, cropped) = match region {
        Some(region) => ((region.x, region.y), (region.width, region.height), true),
        None => ((0, 0), (session.width, session.height), false),
    };
    Ok(Frame {
        path,
        origin,
        size,
        windows,
        pointer: pointer_of(&reply),
        cropped,
    })
}

fn pointer_of(reply: &Value) -> Option<(i32, i32)> {
    let list = reply.get("pointer")?.as_array()?;
    Some((
        i32::try_from(list.first()?.as_i64()?).ok()?,
        i32::try_from(list.get(1)?.as_i64()?).ok()?,
    ))
}

/// Shut the desktop down: every program on it, then the viewer window.
fn close() -> anyhow::Result<String> {
    let Some(session) = read_session() else {
        return Ok("Virtual desktop: not running, nothing to close\n".to_owned());
    };
    let _ = ask_quietly(&session, &json!({"op": "close"}), Duration::from_secs(10));
    // The reply is written before the host exits, so the session file can be
    // gone already; removing it again only matters when the host was stuck.
    let _ = std::fs::remove_file(session_path());
    stop_process(session.pid);
    Ok(format!(
        "Virtual desktop: closed — its programs, its desktop and the `{VIEWER_TITLE}` window are \
         gone\n"
    ))
}

/// Last resort for a host that did not exit on its own. The pid comes from a
/// file, so it is checked to be a PowerShell process first: a recycled pid
/// would otherwise point at somebody else's program.
fn stop_process(pid: u32) {
    let listed = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let is_host = listed
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .to_lowercase()
                .contains("powershell.exe")
        })
        .unwrap_or(false);
    if !is_host {
        return;
    }
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
}

/// The PowerShell that compiles the host and hands it the desktop it manages.
///
/// Every namespace the host needs is imported once at the top of the type
/// definition, because C# insists its `using` clauses come before the first
/// class; the host's own block therefore starts with a class, not usings.
fn host_script() -> String {
    format!(
        "$ErrorActionPreference = 'Stop';\n\
         try {{\n\
         Add-Type -AssemblyName System.Windows.Forms;\n\
         Add-Type -AssemblyName System.Drawing;\n\
         Add-Type -AssemblyName System.Web.Extensions;\n\
         Add-Type -ReferencedAssemblies System.Drawing,System.Windows.Forms,System.Web.Extensions -TypeDefinition @'\n\
         using System.Collections.Generic;\n\
         using System.Diagnostics;\n\
         using System.Drawing.Drawing2D;\n\
         using System.Windows.Forms;\n\
         using System.Web.Script.Serialization;\n\
         {HELPERS}\n{HOST}\n'@;\n\
         [YopesVirtualDesktop]::Run({root}, {WIDTH}, {HEIGHT});\n\
         }} catch {{\n\
         try {{ [System.IO.File]::Delete({session}) }} catch {{ }}\n\
         [System.IO.File]::WriteAllText({failed}, ($_.Exception.Message + ' at ' + $_.ScriptStackTrace));\n\
         exit 1;\n\
         }}\n\
         exit 0;\n",
        root = ps_quote(&root().display().to_string()),
        session = ps_quote(&session_path().display().to_string()),
        failed = ps_quote(&failed_path().display().to_string()),
    )
}

/// `CreateProcess` without a console window; the host is a GUI process.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The host itself. It owns the virtual desktop, the viewer window, and the
/// request loop, and it is the only process that touches either.
const HOST: &str = r#"
public static class YopesVirtualDesktop {
  delegate bool DesktopProc(IntPtr window, IntPtr param);

  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  struct StartupInfo {
    public int cb; public string lpReserved; public string lpDesktop; public string lpTitle;
    public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
    public short wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
  }
  [StructLayout(LayoutKind.Sequential)]
  struct ProcessInfo { public IntPtr hProcess, hThread; public int pid, tid; }
  [StructLayout(LayoutKind.Sequential)]
  struct WindowRect { public int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential)]
  struct Point32 { public int X, Y; }

  [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
  static extern IntPtr CreateDesktop(string name, IntPtr device, IntPtr devmode, int flags, uint access, IntPtr security);
  [DllImport("user32.dll", SetLastError = true)]
  static extern bool EnumDesktopWindows(IntPtr desktop, DesktopProc proc, IntPtr param);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
  [DllImport("user32.dll")] static extern bool IsWindow(IntPtr window);
  [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr window);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out WindowRect rect);
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr window, out WindowRect rect);
  [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr window, ref Point32 point);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int width, int height, uint flags);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder text, int max);
  [DllImport("user32.dll")] static extern int GetWindowThreadProcessId(IntPtr window, out int processId);
  [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
  static extern bool CreateProcess(string app, string command, IntPtr pa, IntPtr ta, bool inherit, uint flags, IntPtr environment, string cwd, ref StartupInfo info, out ProcessInfo process);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);

  // GENERIC_ALL for a window station object: the desktop is ours, so every
  // right on it is ours too.
  const uint DesktopAll = 0x10000000;
  // SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE, and the same with NOMOVE.
  const uint KeepSize = 0x0001 | 0x0004 | 0x0010;
  const uint KeepPlace = 0x0001 | 0x0002 | 0x0010;
  const int Painted = 700;

  static IntPtr desktop;
  static string root, inbox, outbox, desktopName;
  static int width, height, pid;
  static Viewer form;
  static Bitmap canvas;
  static readonly System.Collections.Generic.List<int> spawned = new System.Collections.Generic.List<int>();
  static readonly System.Collections.Generic.Dictionary<long, bool> placed = new System.Collections.Generic.Dictionary<long, bool>();
  static double aimX = -1, aimY = -1, cursorX = -1, cursorY = -1;
  static double viewScale = 1;
  static int viewX, viewY;
  static IntPtr pressWindow;
  static bool pressed, dirty = true;
  static string typedInto = "";
  static int lastAsk, lastPaint;

  // The window the person at the keyboard watches: double buffered, so the
  // frames it copies from the virtual desktop land without flicker.
  public class Viewer : Form {
    public Viewer() {
      DoubleBuffered = true;
      SetStyle(ControlStyles.OptimizedDoubleBuffer | ControlStyles.AllPaintingInWmPaint | ControlStyles.UserPaint, true);
      UpdateStyles();
    }
  }

  public static void Run(string rootDir, int desktopWidth, int desktopHeight) {
    root = rootDir; width = desktopWidth; height = desktopHeight;
    inbox = Path.Combine(root, "in"); outbox = Path.Combine(root, "out");
    Directory.CreateDirectory(inbox); Directory.CreateDirectory(outbox);
    foreach (string stale in Directory.GetFiles(inbox, "*.json")) { try { File.Delete(stale); } catch { } }
    foreach (string stale in Directory.GetFiles(outbox, "*.json")) { try { File.Delete(stale); } catch { } }
    pid = Process.GetCurrentProcess().Id;
    // Named after this host, so a host left over from an earlier run cannot
    // share its desktop and its windows with this one. The desktop dies with
    // the handle this process holds.
    desktopName = "YopesVirtual-" + pid;
    desktop = CreateDesktop(desktopName, IntPtr.Zero, IntPtr.Zero, 0, DesktopAll, IntPtr.Zero);
    if (desktop == IntPtr.Zero) {
      File.WriteAllText(Path.Combine(root, "failed"), "CreateDesktop failed with " + Marshal.GetLastWin32Error());
      return;
    }
    canvas = new Bitmap(width, height);
    Application.EnableVisualStyles();
    form = new Viewer();
    form.Text = "Yopes Virtual Desktop";
    form.BackColor = Color.FromArgb(20, 20, 24);
    form.StartPosition = FormStartPosition.CenterScreen;
    // The viewer is scaled to fit whatever room the user's display has, so a
    // 1280x800 virtual desktop still fits a 1366x768 laptop screen.
    Size room = Screen.PrimaryScreen.WorkingArea.Size;
    form.ClientSize = new Size(
      Math.Min(width, Math.Max(480, room.Width - 80)),
      Math.Min(height, Math.Max(320, room.Height - 80)));
    form.MinimumSize = new Size(480, 320);
    form.KeyPreview = true;
    form.Paint += delegate(object sender, PaintEventArgs e) { Render(e.Graphics); };
    form.Resize += delegate { form.Invalidate(); };
    form.MouseDown += delegate(object sender, MouseEventArgs e) { PointerDown(e); };
    form.MouseMove += delegate(object sender, MouseEventArgs e) { PointerMove(e); };
    form.MouseUp += delegate(object sender, MouseEventArgs e) { PointerUp(e); };
    form.MouseWheel += delegate(object sender, MouseEventArgs e) { PointerWheel(e); };
    form.KeyPress += delegate(object sender, KeyPressEventArgs e) { Pressed(e.KeyChar); };
    form.KeyDown += delegate(object sender, KeyEventArgs e) {
      if (e.KeyCode == Keys.Tab || e.KeyCode == Keys.Enter || e.KeyCode == Keys.Escape ||
          e.KeyCode == Keys.Back || e.KeyCode == Keys.Up || e.KeyCode == Keys.Down ||
          e.KeyCode == Keys.Left || e.KeyCode == Keys.Right) { Named(e.KeyCode); }
    };
    form.FormClosing += delegate { KillAll(); DropSession(); };
    System.Windows.Forms.Timer timer = new System.Windows.Forms.Timer();
    timer.Interval = 55;
    timer.Tick += delegate { Tick(); };
    timer.Start();
    // The idle clock starts now, so the viewer is not mistaken for a leftover
    // on a machine that has been up for longer than the timeout.
    lastAsk = Environment.TickCount;
    lastPaint = Environment.TickCount;
    // The CLI waits for this file: the desktop exists and the loop is armed.
    File.WriteAllText(Path.Combine(root, "session"), pid + " " + width + " " + height);
    Application.Run(form);
  }

  static void DropSession() {
    // A viewer that is gone must not be reused by the next call.
    try { File.Delete(Path.Combine(root, "session")); } catch { }
  }

  static void KillAll() {
    System.Collections.Generic.List<int> owners = new System.Collections.Generic.List<int>();
    owners.AddRange(spawned);
    // A packaged app keeps running after the launcher that started it exits,
    // and the window it left behind is the only handle on it, so the process
    // that owns each window goes too.
    foreach (IntPtr window in Windows()) {
      int owner;
      GetWindowThreadProcessId(window, out owner);
      if (owner > 0) owners.Add(owner);
    }
    foreach (int processId in owners) {
      if (processId == pid) continue;
      try { Process.GetProcessById(processId).Kill(); } catch { }
    }
    spawned.Clear();
  }

  static void Tick() {
    Poll();
    Animate();
    int now = Environment.TickCount;
    if (dirty || now - lastPaint > Painted) {
      Composite();
      dirty = false;
      lastPaint = now;
      // Composite paints the offscreen canvas; the window only shows it when
      // it is asked to paint, and it is not asked when nothing else moves it.
      form.Invalidate();
    }
    // Nobody asked anything for twenty minutes: the viewer is a leftover.
    if (now - lastAsk > 20 * 60 * 1000) { KillAll(); form.Close(); }
  }

  // The pointer the agent aimed at is walked to, so the person watching sees
  // where the next click lands instead of a dot jumping across the window.
  static void Animate() {
    if (aimX < 0) return;
    if (cursorX < 0) { cursorX = aimX; cursorY = aimY; dirty = true; return; }
    double dx = aimX - cursorX, dy = aimY - cursorY;
    if (Math.Abs(dx) < 1.5 && Math.Abs(dy) < 1.5) {
      if (cursorX != aimX || cursorY != aimY) { cursorX = aimX; cursorY = aimY; dirty = true; }
      return;
    }
    cursorX += dx * 0.4; cursorY += dy * 0.4;
    dirty = true;
  }

  // ---- the request loop -------------------------------------------------

  static void Poll() {
    string[] files = Directory.GetFiles(inbox, "*.json");
    if (files.Length == 0) return;
    Array.Sort(files, StringComparer.Ordinal);
    lastAsk = Environment.TickCount;
    int taken = 0;
    foreach (string file in files) {
      if (taken++ >= 4) break;
      string id = Path.GetFileNameWithoutExtension(file);
      string body;
      try { body = File.ReadAllText(file); } catch { continue; }
      string reply;
      try { reply = Handle(body); } catch (Exception error) { reply = "{\"ok\":false,\"error\":" + Quote(error.Message) + "}"; }
      try { File.Delete(file); } catch { }
      try { File.WriteAllText(Path.Combine(outbox, id + ".json"), reply); } catch { }
    }
  }

  static string Handle(string body) {
    JavaScriptSerializer reader = new JavaScriptSerializer();
    reader.MaxJsonLength = 4 * 1024 * 1024;
    System.Collections.Generic.Dictionary<string, object> request =
      reader.Deserialize<System.Collections.Generic.Dictionary<string, object>>(body);
    string op = Str(request, "op", "");
    switch (op) {
      case "ping":
        return "{\"ok\":true,\"pid\":" + pid + ",\"width\":" + width + ",\"height\":" + height + "}";
      case "launch": {
        string command = Str(request, "command", "");
        if (command.Trim().Length == 0) return "{\"ok\":false,\"error\":\"launch needs a command line\"}";
        ProcessInfo process;
        StartupInfo info = new StartupInfo();
        info.cb = Marshal.SizeOf(typeof(StartupInfo));
        info.lpDesktop = desktopName;
        if (!CreateProcess(null, command, IntPtr.Zero, IntPtr.Zero, false, 0, IntPtr.Zero, null, ref info, out process)) {
          return "{\"ok\":false,\"error\":" + Quote("the virtual desktop could not start `" + command + "`: error " + Marshal.GetLastWin32Error()) + "}";
        }
        CloseHandle(process.hProcess); CloseHandle(process.hThread);
        spawned.Add(process.pid);
        dirty = true;
        return "{\"ok\":true,\"pid\":" + process.pid + "}";
      }
      case "steps": {
        object stepsValue;
        if (!request.TryGetValue("steps", out stepsValue) || stepsValue == null) {
          return "{\"ok\":false,\"error\":\"steps needs a list of steps\"}";
        }
        object[] list = AsArray(stepsValue);
        if (list.Length == 0) {
          return "{\"ok\":false,\"error\":\"the steps of this call could not be read\"}";
        }
        string error = RunSteps(list);
        dirty = true;
        if (error != null) return "{\"ok\":false,\"error\":" + Quote(error) + "}";
        return "{\"ok\":true,\"pointer\":" + PointerJson() + ",\"typed\":" + Quote(typedInto) + "}";
      }
      case "capture": {
        string path = Str(request, "file", "");
        if (path.Length == 0) return "{\"ok\":false,\"error\":\"capture needs a file\"}";
        object regionValue;
        System.Collections.Generic.Dictionary<string, object> region =
          request.TryGetValue("region", out regionValue) ? regionValue as System.Collections.Generic.Dictionary<string, object> : null;
        SaveCapture(path, region);
        return "{\"ok\":true," + Geometry() + "}";
      }
      case "close": {
        KillAll();
        DropSession();
        // Answer first, then leave: a close that waited on the message loop
        // would keep the process (and the desktop) alive behind a dead viewer.
        System.Threading.ThreadPool.QueueUserWorkItem(delegate(object state) {
          try { form.BeginInvoke(new Action(delegate { form.Close(); Application.Exit(); })); } catch { }
          System.Threading.Thread.Sleep(1500);
          Environment.Exit(0);
        });
        return "{\"ok\":true}";
      }
      default:
        return "{\"ok\":false,\"error\":" + Quote("unknown request `" + op + "`") + "}";
    }
  }

  // ---- what is on the desktop -------------------------------------------

  static System.Collections.Generic.List<IntPtr> Windows() {
    System.Collections.Generic.List<IntPtr> list = new System.Collections.Generic.List<IntPtr>();
    EnumDesktopWindows(desktop, delegate(IntPtr window, IntPtr param) {
      if (!IsWindowVisible(window)) return true;
      WindowRect rect; GetWindowRect(window, out rect);
      int areaWidth = rect.Right - rect.Left, areaHeight = rect.Bottom - rect.Top;
      if (areaWidth < 8 || areaHeight < 8) return true;
      // Shell overlays (the UAC input indicator, tooltips) have no title and
      // are a few pixels across: they are not windows anyone can drive.
      if (YopesWindowMode.Title(window).Trim().Length == 0 && areaWidth < 120 && areaHeight < 120) return true;
      list.Add(window);
      return true;
    }, IntPtr.Zero);
    return list;
  }

  static string ClassName(IntPtr window) {
    StringBuilder text = new StringBuilder(256);
    GetClassName(window, text, 256);
    return text.ToString();
  }

  static string Geometry() {
    StringBuilder text = new StringBuilder();
    text.Append("\"width\":").Append(width).Append(",\"height\":").Append(height);
    text.Append(",\"pointer\":").Append(PointerJson());
    text.Append(",\"windows\":[");
    bool first = true;
    foreach (IntPtr window in Windows()) {
      WindowRect rect; GetWindowRect(window, out rect);
      if (!first) text.Append(',');
      first = false;
      text.Append("{\"handle\":").Append(window.ToInt64())
          .Append(",\"x\":").Append(rect.Left).Append(",\"y\":").Append(rect.Top)
          .Append(",\"width\":").Append(rect.Right - rect.Left)
          .Append(",\"height\":").Append(rect.Bottom - rect.Top)
          .Append(",\"title\":").Append(Quote(YopesWindowMode.Title(window)))
          .Append(",\"class\":").Append(Quote(ClassName(window))).Append('}');
    }
    return text.Append(']').ToString();
  }

  static string PointerJson() {
    if (aimX < 0) return "null";
    return "[" + ((int)Math.Round(aimX)).ToString() + "," + ((int)Math.Round(aimY)).ToString() + "]";
  }

  // New windows are laid out in a cascade, so a second program does not open
  // exactly on top of the first and hide it from the person watching.
  static void Cascade() {
    int index = placed.Count;
    foreach (IntPtr window in Windows()) {
      if (placed.ContainsKey(window.ToInt64())) continue;
      placed[window.ToInt64()] = true;
      WindowRect rect; GetWindowRect(window, out rect);
      bool atOrigin = Math.Abs(rect.Left) < 12 && Math.Abs(rect.Top) < 12;
      if (!atOrigin || IsZoomed(window)) continue;
      int x = 36 + (index % 6) * 44, y = 34 + (index % 6) * 36;
      SetWindowPos(window, IntPtr.Zero, x, y, 0, 0, KeepSize);
      index++;
    }
  }

  // ---- painting ---------------------------------------------------------

  static void Composite() {
    Cascade();
    using (Graphics paint = Graphics.FromImage(canvas)) {
      paint.Clear(Color.FromArgb(26, 26, 30));
      System.Collections.Generic.List<IntPtr> windows = Windows();
      // EnumDesktopWindows walks the z-order from the top, so the bottom
      // window is drawn first and every window above it covers what it should.
      for (int index = windows.Count - 1; index >= 0; index--) {
        DrawWindow(paint, windows[index]);
      }
      if (cursorX >= 0) DrawPointer(paint, cursorX, cursorY);
    }
    form.Text = "Yopes Virtual Desktop - " + Windows().Count + " window(s)";
  }

  static void DrawWindow(Graphics paint, IntPtr window) {
    WindowRect rect; GetWindowRect(window, out rect);
    int width = rect.Right - rect.Left, height = rect.Bottom - rect.Top;
    if (width <= 0 || height <= 0) return;
    if (rect.Left >= YopesVirtualDesktop.width || rect.Top >= YopesVirtualDesktop.height) return;
    using (Bitmap shot = new Bitmap(width, height)) {
      bool drawn = false;
      try {
        using (Graphics surface = Graphics.FromImage(shot)) {
          IntPtr hdc = surface.GetHdc();
          try { drawn = YopesWindowMode.RenderInto(window, hdc); } finally { surface.ReleaseHdc(hdc); }
        }
      } catch { drawn = false; }
      // A window that draws itself through the compositor only paints while
      // its desktop is the active one; it comes back flat. A labelled
      // rectangle tells the person watching which window that is instead of
      // leaving an empty hole.
      if (!drawn || Uniform(shot)) {
        Placeholder(paint, window, rect);
        return;
      }
      paint.DrawImage(shot, new Rectangle(rect.Left, rect.Top, width, height));
      paint.DrawRectangle(Pens.Black, rect.Left - 1, rect.Top - 1, width + 1, height + 1);
    }
  }

  // Whether every sampled pixel is the same color: the signature of a window
  // that did not paint itself, not of one that happens to be dark.
  static bool Uniform(Bitmap shot) {
    int stepX = Math.Max(1, shot.Width / 16), stepY = Math.Max(1, shot.Height / 16);
    Color first = shot.GetPixel(0, 0);
    for (int y = 0; y < shot.Height; y += stepY) {
      for (int x = 0; x < shot.Width; x += stepX) {
        Color pixel = shot.GetPixel(x, y);
        if (pixel.R != first.R || pixel.G != first.G || pixel.B != first.B) return false;
      }
    }
    return true;
  }

  static void Placeholder(Graphics paint, IntPtr window, WindowRect rect) {
    int width = rect.Right - rect.Left, height = rect.Bottom - rect.Top;
    using (SolidBrush fill = new SolidBrush(Color.FromArgb(38, 38, 46))) {
      paint.FillRectangle(fill, rect.Left, rect.Top, width, height);
    }
    paint.DrawRectangle(Pens.DimGray, rect.Left, rect.Top, width - 1, height - 1);
    string title = YopesWindowMode.Title(window);
    if (title.Trim().Length == 0) title = ClassName(window);
    using (Font font = new Font("Segoe UI", 9F)) {
      paint.DrawString(title, font, Brushes.Gainsboro, rect.Left + 8, rect.Top + 6);
      paint.DrawString("draws itself, so it shows blank on a background desktop", font, Brushes.Gray, rect.Left + 8, rect.Top + 22);
    }
  }

  static void DrawPointer(Graphics paint, double x, double y) {
    using (SolidBrush halo = new SolidBrush(Color.FromArgb(96, 255, 255, 255))) {
      paint.FillEllipse(halo, (float)x - 11, (float)y - 11, 22, 22);
    }
    PointF[] arrow = new PointF[] {
      new PointF((float)x + 1, (float)y + 1),
      new PointF((float)x + 1, (float)y + 17.5f),
      new PointF((float)x + 5.2f, (float)y + 13.4f),
      new PointF((float)x + 8.0f, (float)y + 19.6f),
      new PointF((float)x + 10.7f, (float)y + 18.4f),
      new PointF((float)x + 7.9f, (float)y + 12.4f),
      new PointF((float)x + 13.2f, (float)y + 12.4f),
    };
    paint.FillPolygon(Brushes.Black, arrow);
    paint.DrawPolygon(new Pen(Color.FromArgb(235, 255, 255, 255), 1.5f), arrow);
  }

  static void Render(Graphics paint) {
    if (canvas == null) return;
    Size area = form.ClientSize;
    viewScale = Math.Min((double)area.Width / width, (double)area.Height / height);
    int drawWidth = Math.Max(1, (int)Math.Round(width * viewScale));
    int drawHeight = Math.Max(1, (int)Math.Round(height * viewScale));
    viewX = (area.Width - drawWidth) / 2;
    viewY = (area.Height - drawHeight) / 2;
    paint.InterpolationMode = InterpolationMode.NearestNeighbor;
    paint.PixelOffsetMode = PixelOffsetMode.Half;
    paint.DrawImage(canvas, viewX, viewY, drawWidth, drawHeight);
  }

  // ---- the user driving the window by hand ------------------------------

  static bool ToVirtual(int x, int y, out int vx, out int vy) {
    vx = (int)Math.Round((x - viewX) / viewScale);
    vy = (int)Math.Round((y - viewY) / viewScale);
    return vx >= 0 && vy >= 0 && vx < width && vy < height;
  }

  static IntPtr TargetAt(int x, int y) {
    foreach (IntPtr window in Windows()) {
      WindowRect rect; GetWindowRect(window, out rect);
      if (x >= rect.Left && x < rect.Right && y >= rect.Top && y < rect.Bottom) return window;
    }
    return IntPtr.Zero;
  }

  // The child of `window` at a client point, descended as far as child windows
  // go: the edit control inside a frame, not the frame. A modern app nests its
  // text control two or three deep, and only the innermost one types.
  static IntPtr Deepest(IntPtr window, int x, int y) {
    IntPtr current = window;
    int cx = x, cy = y;
    for (int depth = 0; depth < 8; depth++) {
      int childX, childY;
      IntPtr child = YopesWindowMode.Locate(current, cx, cy, out childX, out childY);
      if (child == IntPtr.Zero || child == current) break;
      current = child; cx = childX; cy = childY;
    }
    return current;
  }

  // The window a virtual point lands in, and that window's client point: the
  // deepest child, so the click or the character reaches the control the
  // person watching sees under the pointer.
  static IntPtr Pointed(int x, int y, out int cx, out int cy) {
    cx = x; cy = y;
    IntPtr window = TargetAt(x, y);
    if (window == IntPtr.Zero) return IntPtr.Zero;
    ClientPoint(window, x, y, out cx, out cy);
    IntPtr deepest = Deepest(window, cx, cy);
    if (deepest != window) ClientPoint(deepest, x, y, out cx, out cy);
    return deepest;
  }

  static bool ClientPoint(IntPtr window, int x, int y, out int cx, out int cy) {
    Point32 origin; origin.X = 0; origin.Y = 0;
    ClientToScreen(window, ref origin);
    cx = x - origin.X; cy = y - origin.Y;
    return true;
  }

  static void PointerDown(MouseEventArgs e) {
    int vx, vy;
    if (!ToVirtual(e.X, e.Y, out vx, out vy)) return;
    Aim(vx, vy);
    dirty = true;
    int cx, cy;
    IntPtr window = Pointed(vx, vy, out cx, out cy);
    if (window == IntPtr.Zero) return;
    int kind = e.Button == MouseButtons.Right ? 1 : (e.Button == MouseButtons.Middle ? 2 : 0);
    pressed = true; pressWindow = window;
    YopesWindowMode.DragBegin(window, cx, cy, kind);
  }

  static void PointerMove(MouseEventArgs e) {
    int vx, vy;
    if (!ToVirtual(e.X, e.Y, out vx, out vy)) return;
    Aim(vx, vy);
    if (!pressed || pressWindow == IntPtr.Zero) return;
    int cx, cy; ClientPoint(pressWindow, vx, vy, out cx, out cy);
    YopesWindowMode.DragStep(pressWindow, cx, cy);
    dirty = true;
  }

  static void PointerUp(MouseEventArgs e) {
    int vx, vy;
    if (!ToVirtual(e.X, e.Y, out vx, out vy)) return;
    if (!pressed) return;
    pressed = false;
    if (pressWindow != IntPtr.Zero) YopesWindowMode.DragEnd(pressWindow);
    pressWindow = IntPtr.Zero;
    dirty = true;
  }

  static void PointerWheel(MouseEventArgs e) {
    int vx, vy;
    if (!ToVirtual(e.X, e.Y, out vx, out vy)) return;
    Aim(vx, vy);
    dirty = true;
    int cx, cy;
    IntPtr window = Pointed(vx, vy, out cx, out cy);
    if (window == IntPtr.Zero) return;
    YopesWindowMode.Scroll(window, cx, cy, e.Delta);
  }

  // Where a character goes. A person types into the control they aimed at, so
  // the control under the agent's pointer wins when it takes text; otherwise
  // the best text control on the desktop, so a call that only says `type`
  // still reaches the document instead of the frame around it.
  static IntPtr Typing() {
    IntPtr pointed = IntPtr.Zero;
    if (aimX >= 0) {
      int cx, cy;
      pointed = Pointed((int)Math.Round(aimX), (int)Math.Round(aimY), out cx, out cy);
      if (pointed != IntPtr.Zero && EditRank(pointed) > 1) return pointed;
    }
    IntPtr best = IntPtr.Zero;
    long bestScore = 0;
    foreach (IntPtr window in Windows()) {
      Consider(window, ref best, ref bestScore);
      // EnumChildWindows walks the whole subtree, so a text control two or
      // three levels down (a WinUI frame around a RichEdit) is still found.
      foreach (IntPtr child in YopesWindowMode.Children(window)) {
        Consider(child, ref best, ref bestScore);
      }
    }
    if (best != IntPtr.Zero) return best;
    if (pointed != IntPtr.Zero) return pointed;
    foreach (IntPtr window in Windows()) return window;
    return IntPtr.Zero;
  }

  // How much a window's class looks like something that takes typed text.
  // A RichEdit outranks the panel that wraps it, even at the same size.
  static int EditRank(IntPtr window) {
    string name = ClassName(window);
    if (name.IndexOf("RichEdit", StringComparison.OrdinalIgnoreCase) >= 0) return 4;
    if (name.IndexOf("Edit", StringComparison.OrdinalIgnoreCase) >= 0) return 3;
    if (name.IndexOf("Document", StringComparison.OrdinalIgnoreCase) >= 0) return 2;
    if (name.IndexOf("Text", StringComparison.OrdinalIgnoreCase) >= 0) return 1;
    if (name.IndexOf("Console", StringComparison.OrdinalIgnoreCase) >= 0) return 1;
    return 0;
  }

  static void Consider(IntPtr window, ref IntPtr best, ref long bestScore) {
    // A text control is worth a look whatever its size: a WinUI frame reports
    // its child site as zero-sized, and the editor inside is the one that
    // takes characters. A window that only holds other windows still has to
    // be big enough to be the one someone meant.
    long area = Area(window);
    if (EditRank(window) == 0 && area < 400) return;
    long score = (long)EditRank(window) * 1000000000L + area;
    if (score > bestScore) {
      bestScore = score;
      best = window;
    }
  }

  static long Area(IntPtr window) {
    WindowRect rect; GetClientRect(window, out rect);
    return (long)(rect.Right - rect.Left) * (rect.Bottom - rect.Top);
  }

  static void Pressed(char character) {
    IntPtr window = Typing();
    if (window == IntPtr.Zero) return;
    YopesWindowMode.TypeInto(window, character.ToString());
    dirty = true;
  }

  static void Named(Keys key) {
    IntPtr window = Typing();
    if (window == IntPtr.Zero) return;
    YopesWindowMode.Press(window, (int)key);
    dirty = true;
  }

  // ---- the agent's steps ------------------------------------------------

  static void Aim(int x, int y) {
    aimX = x; aimY = y;
  }

  // Runs the call's steps in order and returns null when all of them landed,
  // or the message that says which one did not.
  static string RunSteps(object[] steps) {
    typedInto = "";
    foreach (object item in steps) {
      System.Collections.Generic.Dictionary<string, object> step = item as System.Collections.Generic.Dictionary<string, object>;
      if (step == null) continue;
      string type = Str(step, "type", "");
      switch (type) {
        case "move": {
          int x = Int(step, "x", 0), y = Int(step, "y", 0);
          Aim(x, y);
          int cx, cy;
          IntPtr window = Pointed(x, y, out cx, out cy);
          if (window == IntPtr.Zero) return "nothing to point at (" + x + ", " + y + ") on the virtual desktop";
          YopesWindowMode.Move(window, cx, cy);
          break;
        }
        case "click": case "double_click": {
          int x = Int(step, "x", 0), y = Int(step, "y", 0);
          int count = type == "double_click" ? 2 : Math.Max(1, Math.Min(3, Int(step, "count", 1)));
          int kind = Button(Str(step, "button", "left"));
          Aim(x, y);
          int cx, cy;
          IntPtr window = Pointed(x, y, out cx, out cy);
          if (window == IntPtr.Zero) return "nothing to click at (" + x + ", " + y + ") on the virtual desktop";
          YopesWindowMode.Click(window, cx, cy, kind, count);
          break;
        }
        case "scroll": {
          int x = Int(step, "x", 0), y = Int(step, "y", 0), amount = Math.Max(-10, Math.Min(10, Int(step, "amount", 0)));
          Aim(x, y);
          int cx, cy;
          IntPtr window = Pointed(x, y, out cx, out cy);
          if (window == IntPtr.Zero) return "nothing to scroll at (" + x + ", " + y + ") on the virtual desktop";
          YopesWindowMode.Scroll(window, cx, cy, amount * 120);
          break;
        }
        case "drag": {
          int fromX = Int(step, "from_x", 0), fromY = Int(step, "from_y", 0);
          int toX = Int(step, "to_x", 0), toY = Int(step, "to_y", 0);
          int kind = Button(Str(step, "button", "left"));
          Aim(fromX, fromY);
          int cx, cy;
          IntPtr window = Pointed(fromX, fromY, out cx, out cy);
          if (window == IntPtr.Zero) return "nothing to drag at (" + fromX + ", " + fromY + ") on the virtual desktop";
          YopesWindowMode.DragBegin(window, cx, cy, kind);
          int hops = Math.Max(8, Math.Min(24, (int)(Math.Abs(toX - fromX) + Math.Abs(toY - fromY)) / 24));
          for (int index = 1; index <= hops; index++) {
            double eased = (double)index / hops;
            eased = eased * eased * (3 - 2 * eased);
            int x = fromX + (int)Math.Round((toX - fromX) * eased);
            int y = fromY + (int)Math.Round((toY - fromY) * eased);
            int sx, sy; ClientPoint(window, x, y, out sx, out sy);
            YopesWindowMode.DragStep(window, sx, sy);
            Aim(x, y);
            form.Refresh();
            System.Threading.Thread.Sleep(12);
          }
          YopesWindowMode.DragEnd(window);
          break;
        }
        case "type": {
          string text = Str(step, "text", "");
          IntPtr window = Typing();
          if (window == IntPtr.Zero) return "there is no window on the virtual desktop to type into";
          YopesWindowMode.TypeInto(window, text);
          typedInto = ClassName(window);
          break;
        }
        case "key": {
          IntPtr window = Typing();
          if (window == IntPtr.Zero) return "there is no window on the virtual desktop to press keys in";
          typedInto = ClassName(window);
          string chord = Str(step, "chord", "");
          if (chord.Trim().Length > 0) {
            string[] parts = chord.Split('+');
            int[] modifiers = new int[parts.Length - 1];
            for (int index = 0; index < parts.Length - 1; index++) {
              switch (parts[index].Trim().ToLowerInvariant()) {
                case "ctrl": case "control": modifiers[index] = 0x11; break;
                case "alt": modifiers[index] = 0x12; break;
                case "shift": modifiers[index] = 0x10; break;
                case "win": case "windows": modifiers[index] = 0x5B; break;
                default: modifiers[index] = 0; break;
              }
            }
            int key = VirtualKey(parts[parts.Length - 1]);
            if (key == 0) return "unknown key in `" + chord + "`";
            YopesWindowMode.PressChord(window, modifiers, key);
          } else {
            object keysValue;
            object[] keys = step.TryGetValue("keys", out keysValue) ? AsArray(keysValue) : null;
            if (keys == null || keys.Length == 0) return "a key step needs keys or a chord";
            foreach (object name in keys) {
              int key = VirtualKey(Convert.ToString(name));
              if (key == 0) return "unknown key `" + Convert.ToString(name) + "`";
              YopesWindowMode.Press(window, key);
              System.Threading.Thread.Sleep(60);
            }
          }
          break;
        }
        case "wait": {
          int ms = Math.Max(0, Math.Min(10000, Int(step, "ms", 500)));
          System.Threading.Thread.Sleep(ms);
          break;
        }
        case "focus_window": {
          string needle = Str(step, "title", "").ToLowerInvariant();
          bool found = false;
          foreach (IntPtr window in Windows()) {
            if (YopesWindowMode.Title(window).ToLowerInvariant().Contains(needle)) {
              SetWindowPos(window, IntPtr.Zero, 0, 0, 0, 0, KeepPlace);
              found = true;
              break;
            }
          }
          if (!found) return "no window on the virtual desktop has a title containing `" + Str(step, "title", "") + "`";
          break;
        }
        default:
          return "unknown step `" + type + "`";
      }
      dirty = true;
      form.Refresh();
    }
    return null;
  }

  static int Button(string name) {
    switch ((name ?? "").ToLowerInvariant()) {
      case "right": return 1;
      case "middle": return 2;
      default: return 0;
    }
  }

  // The serializer hands JSON arrays back as either an array or an
  // ArrayList, depending on how deep in the document they sat.
  static object[] AsArray(object value) {
    object[] array = value as object[];
    if (array != null) return array;
    System.Collections.ArrayList list = value as System.Collections.ArrayList;
    if (list != null) return list.ToArray();
    return new object[0];
  }

  static int VirtualKey(string name) {
    string upper = (name ?? "").Trim().ToUpperInvariant();
    switch (upper) {
      case "ENTER": case "RETURN": return 0x0D;
      case "TAB": return 0x09;
      case "ESC": case "ESCAPE": return 0x1B;
      case "SPACE": return 0x20;
      case "BACKSPACE": return 0x08;
      case "DELETE": case "DEL": return 0x2E;
      case "INSERT": return 0x2D;
      case "HOME": return 0x24;
      case "END": return 0x23;
      case "PAGEUP": return 0x21;
      case "PAGEDOWN": return 0x22;
      case "UP": return 0x26;
      case "DOWN": return 0x28;
      case "LEFT": return 0x25;
      case "RIGHT": return 0x27;
      case "F1": return 0x70;
      case "F2": return 0x71;
      case "F3": return 0x72;
      case "F4": return 0x73;
      case "F5": return 0x74;
      case "F6": return 0x75;
      case "F7": return 0x76;
      case "F8": return 0x77;
      case "F9": return 0x78;
      case "F10": return 0x79;
      case "F11": return 0x7A;
      case "F12": return 0x7B;
    }
    if (upper.Length == 1) return ((int)upper[0]) & 0x7F;
    return 0;
  }

  // ---- saving a frame ---------------------------------------------------

  static void SaveCapture(string path, System.Collections.Generic.Dictionary<string, object> region) {
    Composite();
    int x = Int(region, "x", 0), y = Int(region, "y", 0);
    int cropWidth = Int(region, "width", 0), cropHeight = Int(region, "height", 0);
    if (region != null && cropWidth > 0 && cropHeight > 0) {
      using (Bitmap crop = new Bitmap(cropWidth, cropHeight)) {
        using (Graphics paint = Graphics.FromImage(crop)) {
          paint.DrawImage(canvas, new Rectangle(0, 0, cropWidth, cropHeight), new Rectangle(x, y, cropWidth, cropHeight), GraphicsUnit.Pixel);
        }
        crop.Save(path, ImageFormat.Png);
      }
      return;
    }
    canvas.Save(path, ImageFormat.Png);
  }

  // ---- small helpers ----------------------------------------------------

  static int Int(System.Collections.Generic.Dictionary<string, object> bag, string key, int fallback) {
    object value;
    if (bag == null || !bag.TryGetValue(key, out value) || value == null) return fallback;
    try { return Convert.ToInt32(value); } catch { return fallback; }
  }

  static string Str(System.Collections.Generic.Dictionary<string, object> bag, string key, string fallback) {
    object value;
    if (bag == null || !bag.TryGetValue(key, out value) || value == null) return fallback;
    return Convert.ToString(value);
  }

  static string Quote(string text) {
    StringBuilder builder = new StringBuilder("\"");
    foreach (char character in text ?? "") {
      if (character == '"' || character == '\\') { builder.Append('\\'); builder.Append(character); }
      else if (character == '\n') builder.Append("\\n");
      else if (character == '\r') builder.Append("\\r");
      else if (character == '\t') builder.Append("\\t");
      else if (character < ' ') builder.Append(' ');
      else builder.Append(character);
    }
    return builder.Append('"').ToString();
  }
}
"#;
