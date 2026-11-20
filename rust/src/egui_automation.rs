//! Opt-in test automation for live desktop testing of the egui frontend.
//!
//! When `GIT_GUI_RUST_AUTOMATION_DIR` is set, the app watches `<dir>/inbox` for
//! `*.json` command files and replays them as egui input events. Injected input
//! never needs the native window to be focused or in the foreground, so a test
//! driver can type text and press shortcuts without stealing focus from the
//! desktop. The app also writes `<dir>/state.json` so the driver can verify the
//! effect of each command.
//!
//! Window focus is virtual while automation is active: native focus changes are
//! ignored and only the `window_focus` command changes what the app sees. This
//! keeps focus-triggered rescans out of shortcut tests unless a test asks for one.

use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::Duration;

pub const AUTOMATION_DIR_ENV: &str = "GIT_GUI_RUST_AUTOMATION_DIR";
const INBOX_POLL_INTERVAL: Duration = Duration::from_millis(50);

pub fn requested() -> bool {
    std::env::var_os(AUTOMATION_DIR_ENV).is_some_and(|dir| !dir.is_empty())
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// Press and release a key, e.g. `{"type":"key","key":"R","ctrl":true}`.
    /// Key names are egui key names such as `Enter`, `F5`, `A`, `Tab`.
    Key {
        key: String,
        #[serde(default)]
        ctrl: bool,
        #[serde(default)]
        shift: bool,
        #[serde(default)]
        alt: bool,
    },
    /// Type text into the widget that has keyboard focus.
    Text { text: String },
    /// Paste text, as the platform integration does for Ctrl+V.
    Paste { text: String },
    /// Copy the selection, as the platform integration does for Ctrl+C.
    Copy,
    /// Cut the selection, as the platform integration does for Ctrl+X.
    Cut,
    /// Click the primary pointer button. Coordinates are window-local egui
    /// points, or physical screen pixels when `screen_pixels` is true.
    Click {
        x: f32,
        y: f32,
        #[serde(default)]
        screen_pixels: bool,
        #[serde(default)]
        ctrl: bool,
        #[serde(default)]
        shift: bool,
        #[serde(default)]
        alt: bool,
    },
    /// Save the app window as a BMP in the automation directory.
    Screenshot { name: String },
    /// Change the virtual window focus seen by the app.
    WindowFocus { focused: bool },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CommandBatch {
    Many(Vec<Command>),
    One(Command),
}

pub fn parse_commands(bytes: &[u8]) -> Result<Vec<Command>, String> {
    match serde_json::from_slice(bytes).map_err(|error| error.to_string())? {
        CommandBatch::Many(commands) => Ok(commands),
        CommandBatch::One(command) => Ok(vec![command]),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum PointerTarget {
    Local(egui::Pos2),
    ScreenPixels(egui::Pos2),
}

/// One frame's worth of injected input. Key chords span two frames because
/// egui tracks modifiers from `ModifiersChanged` events: the shortcut must see
/// the modifiers held in the frame where the key is pressed.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    Events(Vec<egui::Event>),
    PointerPress(PointerTarget, egui::Modifiers),
    PointerRelease(PointerTarget, egui::Modifiers),
    Focus(bool),
    Screenshot(String),
}

fn expand(command: Command) -> Result<Vec<Step>, String> {
    Ok(match command {
        Command::Key {
            key,
            ctrl,
            shift,
            alt,
        } => {
            let key =
                egui::Key::from_name(&key).ok_or_else(|| format!("Unknown key name '{key}'."))?;
            let modifiers = egui::Modifiers {
                alt,
                ctrl,
                shift,
                mac_cmd: false,
                command: ctrl,
            };
            let key_event = |pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            if modifiers.is_none() {
                vec![
                    Step::Events(vec![key_event(true)]),
                    Step::Events(vec![key_event(false)]),
                ]
            } else {
                vec![
                    Step::Events(vec![
                        egui::Event::ModifiersChanged(modifiers),
                        key_event(true),
                    ]),
                    Step::Events(vec![
                        key_event(false),
                        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
                    ]),
                ]
            }
        }
        Command::Text { text } => vec![Step::Events(vec![egui::Event::Text(text)])],
        Command::Paste { text } => vec![Step::Events(vec![egui::Event::Paste(text)])],
        Command::Copy => vec![Step::Events(vec![egui::Event::Copy])],
        Command::Cut => vec![Step::Events(vec![egui::Event::Cut])],
        Command::Click {
            x,
            y,
            screen_pixels,
            ctrl,
            shift,
            alt,
        } => {
            let position = egui::pos2(x, y);
            let target = if screen_pixels {
                PointerTarget::ScreenPixels(position)
            } else {
                PointerTarget::Local(position)
            };
            let modifiers = egui::Modifiers {
                alt,
                ctrl,
                shift,
                mac_cmd: false,
                command: ctrl,
            };
            if modifiers.is_none() {
                vec![
                    Step::PointerPress(target, modifiers),
                    Step::PointerRelease(target, modifiers),
                ]
            } else {
                vec![
                    Step::Events(vec![egui::Event::ModifiersChanged(modifiers)]),
                    Step::PointerPress(target, modifiers),
                    Step::PointerRelease(target, modifiers),
                    Step::Events(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]),
                ]
            }
        }
        Command::WindowFocus { focused } => vec![Step::Focus(focused)],
        Command::Screenshot { name } => vec![Step::Screenshot(name)],
    })
}

#[derive(Serialize)]
struct StateFile<'a, T: Serialize> {
    pid: u32,
    processed_commands: u64,
    pending_steps: usize,
    errors: &'a [String],
    window_focused: bool,
    keyboard_focus: bool,
    pixels_per_point: f32,
    inner_rect: Option<[f32; 4]>,
    app: &'a T,
}

pub struct Automation {
    state_dir: Option<PathBuf>,
    receiver: Receiver<Result<Vec<Command>, String>>,
    /// Each step is paired with whether it finishes its command.
    steps: VecDeque<(Step, bool)>,
    focused: bool,
    processed_commands: u64,
    errors: Vec<String>,
    last_state: String,
}

impl Automation {
    pub fn from_env(context: &egui::Context) -> io::Result<Option<Self>> {
        if !requested() {
            return Ok(None);
        }
        let dir = std::env::var_os(AUTOMATION_DIR_ENV).unwrap_or_default();
        Self::start(PathBuf::from(dir), context.clone()).map(Some)
    }

    pub fn start(dir: PathBuf, context: egui::Context) -> io::Result<Self> {
        let inbox = dir.join("inbox");
        fs::create_dir_all(&inbox)?;
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new()
            .name("automation-inbox".to_owned())
            .spawn(move || watch_inbox(&inbox, &sender, &context))?;
        Ok(Self::with_receiver(Some(dir), receiver))
    }

    pub fn with_receiver(
        state_dir: Option<PathBuf>,
        receiver: Receiver<Result<Vec<Command>, String>>,
    ) -> Self {
        Self {
            state_dir,
            receiver,
            steps: VecDeque::new(),
            focused: true,
            processed_commands: 0,
            errors: Vec::new(),
            last_state: String::new(),
        }
    }

    /// Replaces native focus with the virtual focus and injects the next step.
    pub fn apply(&mut self, context: &egui::Context, raw_input: &mut egui::RawInput) {
        loop {
            match self.receiver.try_recv() {
                Ok(Ok(commands)) => {
                    for command in commands {
                        match expand(command) {
                            Ok(steps) => {
                                let last = steps.len().saturating_sub(1);
                                self.steps.extend(
                                    steps
                                        .into_iter()
                                        .enumerate()
                                        .map(|(index, step)| (step, index == last)),
                                );
                            }
                            Err(error) => {
                                self.errors.push(error);
                                self.processed_commands += 1;
                            }
                        }
                    }
                }
                Ok(Err(error)) => self.errors.push(error),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }

        raw_input
            .events
            .retain(|event| !matches!(event, egui::Event::WindowFocused(_)));
        if let Some((step, finishes_command)) = self.steps.pop_front() {
            match step {
                Step::Events(events) => raw_input.events.extend(events),
                Step::PointerPress(target, modifiers) => {
                    let position = resolve_pointer(target, context, raw_input);
                    raw_input.events.push(egui::Event::PointerMoved(position));
                    raw_input.events.push(egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers,
                    });
                }
                Step::PointerRelease(target, modifiers) => {
                    let position = resolve_pointer(target, context, raw_input);
                    raw_input.events.push(egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers,
                    });
                }
                Step::Focus(focused) => {
                    if self.focused != focused {
                        self.focused = focused;
                        raw_input.events.push(egui::Event::WindowFocused(focused));
                    }
                }
                Step::Screenshot(name) => {
                    let result = self
                        .state_dir
                        .as_ref()
                        .ok_or_else(|| "screenshot requires an automation directory".to_owned())
                        .and_then(|dir| save_window_screenshot(&dir.join(name)));
                    if let Err(error) = result {
                        self.errors.push(error);
                    }
                }
            }
            if finishes_command {
                self.processed_commands += 1;
            }
        }
        raw_input.focused = self.focused;
        if !self.steps.is_empty() {
            context.request_repaint();
        }
    }

    /// Writes `state.json` when the observable state changed.
    pub fn publish_state<T: Serialize>(&mut self, context: &egui::Context, app: &T) {
        let Some(dir) = &self.state_dir else {
            return;
        };
        let inner_rect = context
            .input(|input| input.viewport().inner_rect)
            .map(|rect| [rect.min.x, rect.min.y, rect.max.x, rect.max.y]);
        let state = StateFile {
            pid: std::process::id(),
            processed_commands: self.processed_commands,
            pending_steps: self.steps.len(),
            errors: &self.errors,
            window_focused: self.focused,
            keyboard_focus: context.memory(|memory| memory.focused().is_some()),
            pixels_per_point: context.pixels_per_point(),
            inner_rect,
            app,
        };
        let Ok(serialized) = serde_json::to_string_pretty(&state) else {
            return;
        };
        if serialized == self.last_state {
            return;
        }
        let temporary = dir.join("state.json.tmp");
        if fs::write(&temporary, &serialized).is_ok()
            && fs::rename(&temporary, dir.join("state.json")).is_ok()
        {
            self.last_state = serialized;
        }
    }
}

fn resolve_pointer(
    target: PointerTarget,
    context: &egui::Context,
    raw_input: &egui::RawInput,
) -> egui::Pos2 {
    match target {
        PointerTarget::Local(position) => position,
        PointerTarget::ScreenPixels(position) => {
            let origin = raw_input
                .viewports
                .get(&raw_input.viewport_id)
                .and_then(|viewport| viewport.inner_rect)
                .map_or(egui::Pos2::ZERO, |rect| rect.min);
            let pixels_per_point = context.pixels_per_point();
            egui::pos2(
                position.x / pixels_per_point - origin.x,
                position.y / pixels_per_point - origin.y,
            )
        }
    }
}

#[cfg(windows)]
fn save_window_screenshot(path: &Path) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
    };
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
    };

    struct WindowSearch {
        hwnd: HWND,
        area: i64,
    }

    unsafe extern "system" fn find_main_window(hwnd: HWND, parameter: LPARAM) -> i32 {
        let candidate = parameter as *mut WindowSearch;
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut process) };
        if process == std::process::id() && unsafe { IsWindowVisible(hwnd) } != 0 {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            unsafe {
                if GetWindowRect(hwnd, &mut rect) != 0 {
                    let area =
                        i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top);
                    if area > (*candidate).area {
                        (*candidate).hwnd = hwnd;
                        (*candidate).area = area;
                    }
                }
            }
        }
        1
    }

    let mut search = WindowSearch {
        hwnd: std::ptr::null_mut(),
        area: 0,
    };
    unsafe {
        EnumWindows(
            Some(find_main_window),
            (&mut search) as *mut WindowSearch as LPARAM,
        );
    }
    let hwnd = search.hwnd;
    if hwnd.is_null() {
        return Err("No visible application window was found for screenshot capture".to_owned());
    }
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe {
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return Err("Could not read application window bounds".to_owned());
        }
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width <= 0 || height <= 0 {
        return Err("Application window has invalid screenshot dimensions".to_owned());
    }

    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    unsafe {
        let source = GetDC(std::ptr::null_mut());
        let memory = CreateCompatibleDC(source);
        let bitmap = CreateCompatibleBitmap(source, width, height);
        let previous = SelectObject(memory, bitmap);
        if PrintWindow(hwnd, memory, 2) == 0 {
            SelectObject(memory, previous);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(std::ptr::null_mut(), source);
            return Err("Could not copy application window pixels".to_owned());
        }
        let header = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: pixels.len() as u32,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        let mut info = BITMAPINFO {
            bmiHeader: header,
            bmiColors: [Default::default()],
        };
        let rows = GetDIBits(
            memory,
            bitmap,
            0,
            height as u32,
            pixels.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        SelectObject(memory, previous);
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(std::ptr::null_mut(), source);
        if rows == 0 {
            return Err("Could not read captured window pixels".to_owned());
        }
    }

    let row_bytes = width as usize * 4;
    let image_size = row_bytes * height as usize;
    let mut file = Vec::with_capacity(54 + image_size);
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&(54u32 + image_size as u32).to_le_bytes());
    file.extend_from_slice(&0u32.to_le_bytes());
    file.extend_from_slice(&54u32.to_le_bytes());
    file.extend_from_slice(&40u32.to_le_bytes());
    file.extend_from_slice(&width.to_le_bytes());
    file.extend_from_slice(&(-height).to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&32u16.to_le_bytes());
    file.extend_from_slice(&BI_RGB.to_le_bytes());
    file.extend_from_slice(&(image_size as u32).to_le_bytes());
    file.extend_from_slice(&0i32.to_le_bytes());
    file.extend_from_slice(&0i32.to_le_bytes());
    file.extend_from_slice(&0u32.to_le_bytes());
    file.extend_from_slice(&0u32.to_le_bytes());
    file.extend_from_slice(&pixels);
    fs::write(path, file).map_err(|error| format!("Could not save screenshot: {error}"))
}

#[cfg(not(windows))]
fn save_window_screenshot(_path: &Path) -> Result<(), String> {
    Err("Automated window screenshots are currently supported only on Windows".to_owned())
}

fn watch_inbox(
    inbox: &Path,
    sender: &Sender<Result<Vec<Command>, String>>,
    context: &egui::Context,
) {
    loop {
        if let Some(batches) = take_inbox_batches(inbox) {
            for batch in batches {
                if sender.send(batch).is_err() {
                    return;
                }
            }
            context.request_repaint();
        }
        thread::sleep(INBOX_POLL_INTERVAL);
    }
}

/// Reads and removes `*.json` command files in file-name order. Drivers should
/// write a temporary name first and rename it to `.json` when complete.
fn take_inbox_batches(inbox: &Path) -> Option<Vec<Result<Vec<Command>, String>>> {
    let mut files: Vec<PathBuf> = fs::read_dir(inbox)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    if files.is_empty() {
        return None;
    }
    files.sort();
    let mut batches = Vec::new();
    for path in files {
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if fs::remove_file(&path).is_err() {
            continue;
        }
        batches
            .push(parse_commands(&bytes).map_err(|error| format!("{}: {error}", path.display())));
    }
    Some(batches)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn automation_with(commands: Vec<Command>) -> Automation {
        let (sender, receiver) = mpsc::channel();
        sender.send(Ok(commands)).unwrap();
        Automation::with_receiver(None, receiver)
    }

    fn run_frame(
        context: &egui::Context,
        automation: &mut Automation,
        mut raw_input: egui::RawInput,
        mut content: impl FnMut(&mut egui::Ui),
    ) {
        automation.apply(context, &mut raw_input);
        let mut output = context.run_ui(raw_input, |ui| content(ui));
        output.textures_delta.clear();
    }

    #[test]
    fn modifier_shortcuts_are_visible_in_the_frame_that_presses_the_key() {
        let context = egui::Context::default();
        let mut automation = automation_with(vec![Command::Key {
            key: "R".to_owned(),
            ctrl: true,
            shift: false,
            alt: false,
        }]);
        let mut ctrl_r_frames = 0;
        for _ in 0..3 {
            run_frame(&context, &mut automation, egui::RawInput::default(), |ui| {
                if ui.input(|input| input.modifiers.ctrl && input.key_pressed(egui::Key::R)) {
                    ctrl_r_frames += 1;
                }
            });
        }
        assert_eq!(ctrl_r_frames, 1);
        assert_eq!(automation.processed_commands, 1);
        assert!(!context.input(|input| input.modifiers.ctrl));
    }

    #[test]
    fn clicks_focus_a_text_field_and_text_is_typed_into_it() {
        let context = egui::Context::default();
        let mut text = String::new();
        let mut field_rect = egui::Rect::NOTHING;
        let mut idle = automation_with(Vec::new());
        run_frame(&context, &mut idle, egui::RawInput::default(), |ui| {
            field_rect = ui.text_edit_singleline(&mut text).rect;
        });
        let center = field_rect.center();
        let mut automation = automation_with(vec![
            Command::Click {
                x: center.x,
                y: center.y,
                screen_pixels: false,
                ctrl: false,
                shift: false,
                alt: false,
            },
            Command::Text {
                text: "typed".to_owned(),
            },
            Command::Key {
                key: "Backspace".to_owned(),
                ctrl: false,
                shift: false,
                alt: false,
            },
        ]);
        for _ in 0..6 {
            run_frame(&context, &mut automation, egui::RawInput::default(), |ui| {
                ui.text_edit_singleline(&mut text);
            });
        }
        assert_eq!(text, "type");
        assert_eq!(automation.processed_commands, 3);
    }

    #[test]
    fn screenshot_command_queues_a_single_step() {
        let commands =
            parse_commands(br#"{"type":"screenshot","name":"options-iteration.bmp"}"#).unwrap();
        assert_eq!(
            commands,
            vec![Command::Screenshot {
                name: "options-iteration.bmp".to_owned()
            }]
        );
        let context = egui::Context::default();
        let mut automation = automation_with(commands);
        run_frame(&context, &mut automation, egui::RawInput::default(), |_| {});
        assert_eq!(automation.processed_commands, 1);
        assert_eq!(
            automation.errors,
            ["screenshot requires an automation directory"]
        );
    }

    #[test]
    fn native_focus_changes_are_replaced_by_virtual_focus() {
        let context = egui::Context::default();
        let mut automation = automation_with(vec![Command::WindowFocus { focused: false }]);
        let mut seen = Vec::new();
        for native_focus in [false, true, true] {
            let raw_input = egui::RawInput {
                focused: native_focus,
                events: vec![egui::Event::WindowFocused(native_focus)],
                ..Default::default()
            };
            run_frame(&context, &mut automation, raw_input, |ui| {
                seen.push(ui.input(|input| input.focused));
            });
        }
        assert_eq!(seen, [false, false, false]);
    }

    #[test]
    fn inbox_files_are_parsed_in_name_order_and_removed() {
        let inbox = std::env::temp_dir().join(format!(
            "git-gui-rust-automation-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&inbox).unwrap();
        fs::write(inbox.join("002.json"), r#"{"type":"copy"}"#).unwrap();
        fs::write(
            inbox.join("001.json"),
            r#"[{"type":"text","text":"a"},{"type":"key","key":"F5","shift":true}]"#,
        )
        .unwrap();
        fs::write(inbox.join("003.json.tmp"), "incomplete").unwrap();
        fs::write(inbox.join("004.json"), r#"{"type":"unknown"}"#).unwrap();

        let batches = take_inbox_batches(&inbox).unwrap();

        assert_eq!(batches.len(), 3);
        assert_eq!(
            batches[0].as_ref().unwrap(),
            &vec![
                Command::Text {
                    text: "a".to_owned()
                },
                Command::Key {
                    key: "F5".to_owned(),
                    ctrl: false,
                    shift: true,
                    alt: false,
                },
            ]
        );
        assert_eq!(batches[1].as_ref().unwrap(), &vec![Command::Copy]);
        assert!(batches[2].is_err());
        let remaining: Vec<_> = fs::read_dir(&inbox)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(remaining, ["003.json.tmp"]);
        fs::remove_dir_all(&inbox).unwrap();
    }
}
