use git_gui_rust_core::{
    BlameLine, CancellationToken, CommitSummary, ConflictSide, DiffOptions, FileStatus,
    GuiBehaviorOptions, GuiFont, GuiPaneGeometry, GuiTool, GuiToolConfigScope, GuiWindowGeometry,
    MergeResult, Repository, RepositorySnapshot, RevertUndo, TreeFile, UpstreamStatus,
    append_signoff, diff_hunk_patch,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

type Handle = *mut c_void;
type WindowProc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;
type SubclassProc = unsafe extern "system" fn(Handle, u32, usize, isize, usize, usize) -> isize;

const WS_OVERLAPPEDWINDOW: u32 = 0x00cf_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_HSCROLL: u32 = 0x0010_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const LBS_NOTIFY: u32 = 0x0001;
const LBS_NOINTEGRALHEIGHT: u32 = 0x0100;
const LBS_EXTENDEDSEL: u32 = 0x0800;
const LBS_OWNERDRAWFIXED: u32 = 0x0010;
const LBS_HASSTRINGS: u32 = 0x0040;
const CBS_DROPDOWNLIST: u32 = 0x0003;
const CBS_DROPDOWN: u32 = 0x0002;
const ES_MULTILINE: u32 = 0x0004;
const ES_WANTRETURN: u32 = 0x1000;
const ES_AUTOVSCROLL: u32 = 0x0040;
const ES_AUTOHSCROLL: u32 = 0x0080;
const ES_READONLY: u32 = 0x0800;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_ACTIVATE: u32 = 0x0006;
const WM_CLOSE: u32 = 0x0010;
const WM_DRAWITEM: u32 = 0x002b;
const WM_COMMAND: u32 = 0x0111;
const WM_KEYDOWN: u32 = 0x0100;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_MBUTTONUP: u32 = 0x0208;
const WM_MBUTTONDBLCLK: u32 = 0x0209;
const WM_CONTEXTMENU: u32 = 0x007b;
const WM_DPICHANGED: u32 = 0x02e0;
const WM_INITMENUPOPUP: u32 = 0x0117;
const WM_APP_RELAYOUT: u32 = 0x8001;
const WM_APP_WORKER: u32 = 0x8000;
const WM_APP_REFRESH: u32 = 0x8003;
const EN_CHANGE: u16 = 0x0300;
const VK_CONTROL: i32 = 0x11;
const VK_RETURN: usize = 0x0d;
const VK_SPACE: usize = 0x20;
const VK_R: usize = 0x52;
const VK_S: usize = 0x53;
const VK_F: usize = 0x46;
const VK_F7: usize = 0x76;
const VK_SHIFT: i32 = 0x10;
const WM_SETFONT: u32 = 0x0030;
const WM_SETTEXT: u32 = 0x000c;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_ADDSTRING: u32 = 0x0180;
const LB_GETTEXT: u32 = 0x0189;
const LB_GETTEXTLEN: u32 = 0x018a;
const LB_ITEMFROMPOINT: u32 = 0x01a9;
const LB_SETITEMHEIGHT: u32 = 0x01a0;
const LB_GETCURSEL: u32 = 0x0188;
const LB_SETCURSEL: u32 = 0x0186;
const LB_GETSELCOUNT: u32 = 0x0190;
const LB_GETSELITEMS: u32 = 0x0191;
const CB_ADDSTRING: u32 = 0x0143;
const CB_GETCURSEL: u32 = 0x0147;
const CB_RESETCONTENT: u32 = 0x014b;
const CB_SETCURSEL: u32 = 0x014e;
const BM_GETCHECK: u32 = 0x00f0;
const BM_SETCHECK: u32 = 0x00f1;
const EM_GETSEL: u32 = 0x00b0;
const EM_SETSEL: u32 = 0x00b1;
const EM_LINESCROLL: u32 = 0x00b6;
const EM_GETFIRSTVISIBLELINE: u32 = 0x00ce;
const EM_GETSCROLLPOS: u32 = 0x04dd;
const EM_SETSCROLLPOS: u32 = 0x04de;
const EM_SETCHARFORMAT: u32 = 0x0444;
const EM_EXLIMITTEXT: u32 = 0x0435;
const SCF_SELECTION: usize = 0x0001;
const CFM_BOLD: u32 = 0x0000_0001;
const CFE_BOLD: u32 = 0x0000_0001;
const CFM_COLOR: u32 = 0x4000_0000;
const CFM_BACKCOLOR: u32 = 0x0400_0000;
const LBN_SELCHANGE: u16 = 1;
const LBN_DBLCLK: u16 = 2;
const CBN_SELCHANGE: u16 = 1;
const BN_CLICKED: u16 = 0;
const BST_CHECKED: isize = 1;
const GWLP_USERDATA: i32 = -21;
const SW_SHOW: i32 = 5;

const ID_STAGED_LABEL: u16 = 100;
const ID_STAGED_LIST: u16 = 101;
const ID_UNSTAGED_LABEL: u16 = 102;
const ID_UNSTAGED_LIST: u16 = 103;
const ID_DIFF: u16 = 104;
const ID_REFRESH: u16 = 105;
const ID_STAGE: u16 = 106;
const ID_UNSTAGE: u16 = 107;
const ID_COMMIT_MESSAGE: u16 = 108;
const ID_COMMIT: u16 = 109;
const ID_STATUS: u16 = 110;
const ID_STAGE_ALL: u16 = 111;
const ID_UNSTAGE_ALL: u16 = 112;
const ID_BRANCH_LIST: u16 = 113;
const ID_SWITCH_BRANCH: u16 = 114;
const ID_AMEND_CHECK: u16 = 115;
const ID_BRANCH_NAME: u16 = 116;
const ID_CREATE_BRANCH: u16 = 117;
const ID_DELETE_BRANCH: u16 = 118;
const ID_DISCARD: u16 = 119;
const ID_HISTORY_LABEL: u16 = 120;
const ID_HISTORY_LIST: u16 = 121;
const ID_ABORT_MERGE: u16 = 122;
const ID_MERGE_BRANCH: u16 = 123;
const ID_SIGN_OFF: u16 = 124;
const ID_REMOTE_LIST: u16 = 125;
const ID_FETCH: u16 = 126;
const ID_PULL: u16 = 127;
const ID_PUSH: u16 = 128;
const ID_SET_UPSTREAM: u16 = 129;
const ID_FORCE_WITH_LEASE: u16 = 130;
const ID_CANCEL_OPERATION: u16 = 131;
const ID_EXPLORE: u16 = 132;
const ID_GIT_BASH: u16 = 133;
const ID_VISUALIZE_CURRENT: u16 = 134;
const ID_VISUALIZE_ALL: u16 = 135;
const ID_STAGE_HUNK: u16 = 136;
const ID_STAGE_LINE: u16 = 137;
const ID_REVERT_HUNK: u16 = 138;
const ID_REVERT_LINE: u16 = 139;
const ID_UNDO_REVERT: u16 = 140;
const ID_TAG_LIST: u16 = 141;
const ID_TAG_NAME: u16 = 142;
const ID_CREATE_TAG: u16 = 143;
const ID_DELETE_TAG: u16 = 144;
const ID_PUSH_TAG: u16 = 145;
const ID_DELETE_REMOTE_TAG: u16 = 146;
const ID_TOOL_LIST: u16 = 147;
const ID_RUN_TOOL: u16 = 148;
const ID_BLAME: u16 = 149;
const ID_REMOVE_REMOTE: u16 = 150;
const ID_ADD_REMOTE: u16 = 151;
const ID_PRUNE: u16 = 152;
const ID_OPTIONS: u16 = 153;
const ID_BROWSE_FILES: u16 = 154;
const ID_DELETE_REMOTE_BRANCH: u16 = 155;
const ID_USE_OURS: u16 = 156;
const ID_USE_THEIRS: u16 = 157;
const ID_MARK_RESOLVED: u16 = 158;
const ID_SHOW_BASE: u16 = 159;
const ID_MERGE_TOOL: u16 = 160;
const ID_ADD_TOOL: u16 = 161;
const ID_REMOVE_TOOL: u16 = 162;
const ID_PUSH_DIALOG: u16 = 163;
const PROMPT_NAME: u16 = 200;
const PROMPT_URL: u16 = 201;
const PROMPT_OK: u16 = 202;
const PROMPT_CANCEL: u16 = 203;
const TAG_PROMPT_TARGET: u16 = 210;
const TAG_PROMPT_MESSAGE: u16 = 211;
const TAG_PROMPT_SIGNED: u16 = 212;
const TAG_PROMPT_OK: u16 = 213;
const TAG_PROMPT_CANCEL: u16 = 214;
const TOOL_PROMPT_ARGS: u16 = 220;
const TOOL_PROMPT_REVISION: u16 = 221;
const TOOL_PROMPT_OK: u16 = 222;
const TOOL_PROMPT_CANCEL: u16 = 223;
const OPTIONS_PRUNE: u16 = 230;
const OPTIONS_TRUST_MTIME: u16 = 231;
const OPTIONS_WARN_DETACHED: u16 = 232;
const OPTIONS_WHOLE_FILE: u16 = 233;
const OPTIONS_CONTEXT: u16 = 234;
const OPTIONS_SAVE: u16 = 235;
const OPTIONS_CANCEL: u16 = 236;
const OPTIONS_SHOW_UNTRACKED: u16 = 237;
const OPTIONS_AUTOSIZE: u16 = 238;
const OPTIONS_TEXTCONV: u16 = 239;
const OPTIONS_USER_NAME: u16 = 253;
const OPTIONS_USER_EMAIL: u16 = 254;
const OPTIONS_MERGE_TOOL: u16 = 255;
const OPTIONS_DIFF_OPTS: u16 = 256;
const OPTIONS_BROWSER: u16 = 257;
const OPTIONS_BRANCH_TEMPLATE: u16 = 258;
const OPTIONS_SPELLING: u16 = 259;
const OPTIONS_COMMIT_WIDTH: u16 = 265;
const OPTIONS_MERGE_SUMMARY: u16 = 266;
const OPTIONS_MERGE_VERBOSITY: u16 = 267;
const OPTIONS_MERGE_DIFFSTAT: u16 = 268;
const OPTIONS_GLOBAL: u16 = 269;
const OPTIONS_UI_FONT_FAMILY: u16 = 298;
const OPTIONS_UI_FONT_SIZE: u16 = 299;
const OPTIONS_DIFF_FONT_FAMILY: u16 = 300;
const OPTIONS_DIFF_FONT_SIZE: u16 = 301;
const ID_BRANCH_LABEL: u16 = 302;
const ID_REMOTE_LABEL: u16 = 303;
const ID_TAGS_LABEL: u16 = 304;
const ID_TOOL_LABEL: u16 = 305;
const ID_COMMIT_LABEL: u16 = 323;
const ID_DIFF_HEADER_STATUS: u16 = 324;
const ID_DIFF_HEADER_PATH: u16 = 325;
const ID_DIFF_NEXT: u16 = 326;
const ID_DIFF_PREVIOUS: u16 = 327;
const ID_RENAME_BRANCH: u16 = 328;
const ID_RESET_BRANCH: u16 = 329;
const RENAME_OLD: u16 = 330;
const RENAME_NEW: u16 = 331;
const RENAME_OK: u16 = 332;
const RENAME_CANCEL: u16 = 333;
const ID_DATABASE_STATS: u16 = 334;
const ID_DATABASE_COMPRESS: u16 = 335;
const ID_DATABASE_VERIFY: u16 = 336;
const ID_COPY_PATH: u16 = 337;
const ID_COPY_UNIX_PATH: u16 = 338;
const ID_DIFF_GUTTER: u16 = 339;
const ID_DIFF_SEARCH_COMMAND: u16 = 340;
const ID_DIFF_MAP: u16 = 341;
const WM_APP_GUTTER: u32 = 0x8002;
const ID_BUSY_PROGRESS: u16 = 342;
const WM_PAINT: u32 = 0x000f;
const SS_NOTIFY: u32 = 0x0100;
const ID_QUIT: u16 = 306;
const ID_ABOUT: u16 = 307;
const ID_EDIT_UNDO: u16 = 308;
const ID_EDIT_CUT: u16 = 309;
const ID_EDIT_COPY: u16 = 310;
const ID_EDIT_PASTE: u16 = 311;
const ID_EDIT_DELETE: u16 = 312;
const ID_EDIT_SELECT_ALL: u16 = 313;
const ID_CHECKOUT_REVISION: u16 = 314;
const CHECKOUT_LOCAL: u16 = 315;
const CHECKOUT_TRACKING: u16 = 316;
const CHECKOUT_TAG: u16 = 317;
const CHECKOUT_EXPRESSION: u16 = 318;
const CHECKOUT_LIST: u16 = 319;
const CHECKOUT_TEXT: u16 = 320;
const CHECKOUT_OK: u16 = 321;
const CHECKOUT_CANCEL: u16 = 322;
const TOOL_MENU_COMMAND_BASE: u16 = 1000;
/// Toolbar actions that, like Tcl, live only in the menu bar.
const MENU_ONLY_CONTROLS: [u16; 13] = [
    ID_EXPLORE,
    ID_GIT_BASH,
    ID_VISUALIZE_CURRENT,
    ID_VISUALIZE_ALL,
    ID_OPTIONS,
    ID_BROWSE_FILES,
    ID_BLAME,
    ID_ADD_REMOTE,
    ID_REMOVE_REMOTE,
    ID_DELETE_REMOTE_BRANCH,
    ID_ADD_TOOL,
    ID_REMOVE_TOOL,
    ID_MERGE_BRANCH,
];
/// Merge controls shown as buttons only while a merge or conflict is in progress.
const CONFLICT_CONTROLS: [u16; 6] = [
    ID_ABORT_MERGE,
    ID_USE_OURS,
    ID_USE_THEIRS,
    ID_MARK_RESOLVED,
    ID_SHOW_BASE,
    ID_MERGE_TOOL,
];
const PRIMARY_ACTIONS: [u16; 5] = [
    ID_REFRESH,
    ID_STAGE_ALL,
    ID_SIGN_OFF,
    ID_COMMIT,
    ID_PUSH_DIALOG,
];
const COMPACT_MENU_CONTROLS: [u16; 13] = [
    ID_STAGE,
    ID_UNSTAGE,
    ID_UNSTAGE_ALL,
    ID_DISCARD,
    ID_STAGE_HUNK,
    ID_STAGE_LINE,
    ID_REVERT_HUNK,
    ID_REVERT_LINE,
    ID_UNDO_REVERT,
    ID_SWITCH_BRANCH,
    ID_CREATE_BRANCH,
    ID_DELETE_BRANCH,
    ID_RUN_TOOL,
];
const INTERNAL_TOOLBAR_CONTROLS: [u16; 26] = [
    ID_BRANCH_LABEL,
    ID_BRANCH_LIST,
    ID_BRANCH_NAME,
    ID_REMOTE_LABEL,
    ID_REMOTE_LIST,
    ID_TAGS_LABEL,
    ID_TAG_LIST,
    ID_TAG_NAME,
    ID_TOOL_LABEL,
    ID_TOOL_LIST,
    ID_PRUNE,
    ID_SET_UPSTREAM,
    ID_FORCE_WITH_LEASE,
    ID_FETCH,
    ID_PULL,
    ID_CANCEL_OPERATION,
    ID_CREATE_TAG,
    ID_DELETE_TAG,
    ID_PUSH_TAG,
    ID_DELETE_REMOTE_TAG,
    ID_ADD_REMOTE,
    ID_REMOVE_REMOTE,
    ID_DELETE_REMOTE_BRANCH,
    ID_ADD_TOOL,
    ID_REMOVE_TOOL,
    ID_PUSH,
];
const BROWSER_REVISION: u16 = 240;
const BROWSER_LOAD_COMMITTED: u16 = 241;
const BROWSER_LOAD_WORKTREE: u16 = 242;
const BROWSER_FILE_LIST: u16 = 243;
const BROWSER_PREVIEW: u16 = 244;
const BROWSER_BLAME: u16 = 245;
const BROWSER_CLOSE: u16 = 246;
const BROWSER_FILTER: u16 = 247;
const BROWSER_BLAME_PARENT: u16 = 248;
const BROWSER_BLAME_HISTORY: u16 = 249;
const BROWSER_SHOW_CONTENTS: u16 = 250;
const BROWSER_COMMIT_DETAIL: u16 = 251;
const BROWSER_OPEN_SUBMODULE: u16 = 252;
const REMOTE_DELETE_LIST: u16 = 260;
const REMOTE_DELETE_BRANCH: u16 = 261;
const REMOTE_DELETE_SAFE: u16 = 262;
const REMOTE_DELETE_OK: u16 = 263;
const REMOTE_DELETE_CANCEL: u16 = 264;
const TOOL_ADD_NAME: u16 = 270;
const TOOL_ADD_COMMAND: u16 = 271;
const TOOL_ADD_GLOBAL: u16 = 272;
const TOOL_ADD_CONFIRM: u16 = 273;
const TOOL_ADD_NEEDS_FILE: u16 = 274;
const TOOL_ADD_NO_CONSOLE: u16 = 275;
const TOOL_ADD_NO_RESCAN: u16 = 276;
const TOOL_ADD_ARG_PROMPT: u16 = 277;
const TOOL_ADD_REV_PROMPT: u16 = 278;
const TOOL_ADD_OK: u16 = 279;
const TOOL_ADD_CANCEL: u16 = 280;
const PUSH_BRANCH_LIST: u16 = 290;
const PUSH_REMOTE: u16 = 291;
const PUSH_URL: u16 = 292;
const PUSH_THIN: u16 = 293;
const PUSH_TAGS: u16 = 294;
const PUSH_FORCE: u16 = 295;
const PUSH_OK: u16 = 296;
const PUSH_CANCEL: u16 = 297;
const MB_YESNO: u32 = 0x0004;
const MB_ICONWARNING: u32 = 0x0030;
const MB_DEFBUTTON2: u32 = 0x0100;
const IDYES: i32 = 6;

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Point {
    x: i32,
    y: i32,
}

#[link(name = "comctl32")]
unsafe extern "system" {
    fn SetWindowSubclass(
        window: Handle,
        procedure: Option<SubclassProc>,
        id: usize,
        reference_data: usize,
    ) -> i32;
    fn DefSubclassProc(window: Handle, message: u32, wparam: usize, lparam: isize) -> isize;
}

fn main_window_title(root: &std::path::Path) -> String {
    let name = root
        .file_name()
        .unwrap_or(root.as_os_str())
        .to_string_lossy();
    format!("{name} - Git GUI Rust ({})", root.display())
}

fn selected_file_path_text(root: &std::path::Path, path: &std::path::Path, unix: bool) -> String {
    let text = root.join(path).to_string_lossy().into_owned();
    if unix {
        text.replace('\\', "/")
    } else {
        text.replace('/', "\\")
    }
}

unsafe fn copy_selected_file_path(app: &App, unix: bool) {
    let Some(selection) = app.selected_file.as_ref() else {
        set_text(app.status_text, "Select a file first.");
        return;
    };
    let text = selected_file_path_text(app.repository.root(), &selection.path, unix);
    let result = unsafe { copy_unicode_text(GetParent(app.staged_list), &text) };
    match result {
        Ok(()) => set_text(
            app.status_text,
            if unix {
                "Copied Unix path."
            } else {
                "Copied path."
            },
        ),
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn copy_unicode_text(owner: Handle, text: &str) -> io::Result<()> {
    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;
    let text = wide(text);
    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, text.len() * 2) };
    if memory.is_null() {
        return Err(io::Error::last_os_error());
    }
    let buffer = unsafe { GlobalLock(memory) };
    if buffer.is_null() {
        unsafe { GlobalFree(memory) };
        return Err(io::Error::last_os_error());
    }
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), buffer.cast::<u16>(), text.len());
        GlobalUnlock(memory);
    }
    if unsafe { OpenClipboard(owner) } == 0 {
        unsafe { GlobalFree(memory) };
        return Err(io::Error::last_os_error());
    }
    let result = if unsafe { EmptyClipboard() } == 0 {
        Err(io::Error::last_os_error())
    } else if unsafe { SetClipboardData(CF_UNICODETEXT, memory) }.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    };
    unsafe { CloseClipboard() };
    if result.is_err() {
        unsafe { GlobalFree(memory) };
    }
    result
}

#[repr(C)]
struct DrawItemStruct {
    control_type: u32,
    control_id: u32,
    item_id: u32,
    item_action: u32,
    item_state: u32,
    item_window: Handle,
    dc: Handle,
    item_rect: Rect,
    item_data: usize,
}

struct RenameBranchPrompt {
    old: Handle,
    new: Handle,
    branches: Vec<String>,
    done: bool,
    values: Option<(String, String)>,
}

fn main_window_header_colors() -> (u32, u32) {
    (0x0090_ee_90, 0x007a_a0_ff)
}

fn about_text() -> String {
    format!(
        "Git GUI Rust {}\n\n\
         Native Windows port of git-gui.\n\
         UI framework: Win32 (User32/Common Controls 6, Rich Edit 5.0)\n\
         Rust bindings: windows-sys 0.61",
        env!("CARGO_PKG_VERSION")
    )
}

fn main_window_diff_header_color() -> u32 {
    0x0000_d7_ff
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct MonitorInfo {
    size: u32,
    monitor: Rect,
    work: Rect,
    flags: u32,
}

#[repr(C)]
struct Message {
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    point: Point,
}

#[repr(C)]
#[repr(C)]
struct CharFormat2W {
    size: u32,
    mask: u32,
    effects: u32,
    height: i32,
    offset: i32,
    color: u32,
    char_set: u8,
    pitch_and_family: u8,
    face_name: [u16; 32],
    weight: u16,
    spacing: i16,
    background: u32,
    locale: u32,
    reserved: u32,
    style: i16,
    kerning: u16,
    underline_type: u8,
    animation: u8,
    revision_author: u8,
    reserved1: u8,
}

impl CharFormat2W {
    fn for_color(color: u32, background: u32, bold: bool) -> Self {
        let mask = CFM_COLOR | if background == 0 { 0 } else { CFM_BACKCOLOR } | CFM_BOLD;
        Self {
            size: std::mem::size_of::<Self>() as u32,
            mask,
            effects: if bold { CFE_BOLD } else { 0 },
            height: 0,
            offset: 0,
            color,
            char_set: 0,
            pitch_and_family: 0,
            face_name: [0; 32],
            weight: 0,
            spacing: 0,
            background,
            locale: 0,
            reserved: 0,
            style: 0,
            kerning: 0,
            underline_type: 0,
            animation: 0,
            revision_author: 0,
            reserved1: 0,
        }
    }
}

#[repr(C)]
struct WindowClassW {
    style: u32,
    window_proc: Option<WindowProc>,
    class_extra: i32,
    window_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu_name: *const u16,
    class_name: *const u16,
}

#[repr(C)]
struct CreateStructW {
    create_params: *mut c_void,
    instance: Handle,
    menu: Handle,
    parent: Handle,
    height: i32,
    width: i32,
    y: i32,
    x: i32,
    style: i32,
    name: *const u16,
    class: *const u16,
    extended_style: u32,
}

struct App {
    repository: Repository,
    branches: Vec<String>,
    remote_branches: Vec<String>,
    current_head: String,
    commits: Vec<CommitSummary>,
    merge_in_progress: bool,
    upstream: Option<UpstreamStatus>,
    remotes: Vec<String>,
    tags: Vec<String>,
    gui_tools: Vec<GuiTool>,
    tool_menu: Handle,
    statuses: Vec<FileStatus>,
    staged_indices: Vec<usize>,
    unstaged_indices: Vec<usize>,
    staged_label: Handle,
    staged_list: Handle,
    unstaged_label: Handle,
    unstaged_list: Handle,
    branch_list: Handle,
    branch_name: Handle,
    history_label: Handle,
    history_list: Handle,
    diff_view: Handle,
    status_text: Handle,
    commit_message: Handle,
    amend_check: Handle,
    selected_file: Option<DiffSelection>,
    diff_search: String,
    window_was_focused: bool,
    window_focused: Option<bool>,
    worker: Option<Receiver<WorkerResult>>,
    worker_token: Option<CancellationToken>,
    worker_cancellable: bool,
    refresh_receiver: Option<Receiver<RefreshResult>>,
    refresh_generation: u64,
    last_revert: Option<RevertUndo>,
    diff_options: DiffOptions,
    pane_geometry: Option<GuiPaneGeometry>,
    pane_drag: Option<PaneDrag>,
    pane_bounds: Option<PaneBounds>,
    fonts: Option<GuiFontHandles>,
    staged_header_brush: Handle,
    unstaged_header_brush: Handle,
    diff_header_brush: Handle,
    citool: bool,
    citool_amend: bool,
    citool_committed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PaneDrag {
    FileColumn,
    StagedHeight,
}

#[derive(Clone, Copy)]
enum ContextMenuKind {
    File,
    Diff,
}

#[derive(Clone)]
struct DiffSelection {
    path: PathBuf,
    index_status: char,
    staged: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct DiffViewPosition {
    selection_start: i32,
    selection_end: i32,
    first_visible_line: i32,
    scroll: Point,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NetworkOperation {
    Fetch,
    Pull,
    Push,
}

#[derive(Clone, Debug)]
enum LocalBranchOperation {
    SwitchLocal(String),
    CheckoutTracking(String),
    CheckoutDetached(String),
    Merge(String),
    Create(String),
    Delete(String),
}

#[derive(Clone, Debug)]
enum LocalMutation {
    Stage(PathBuf),
    Unstage(PathBuf),
    StageAll,
    UnstageAll,
    StageHunk {
        path: PathBuf,
        hunk_index: usize,
        unstage: bool,
        options: DiffOptions,
    },
    StageLines {
        path: PathBuf,
        changes: Vec<(usize, String)>,
        unstage: bool,
        options: DiffOptions,
    },
    RevertHunk {
        path: PathBuf,
        hunk_index: usize,
        untracked: bool,
        options: DiffOptions,
    },
    RevertLines {
        path: PathBuf,
        changes: Vec<(usize, String)>,
        options: DiffOptions,
    },
    UndoRevert(RevertUndo),
    Discard(PathBuf),
    Commit {
        message: String,
        amend: bool,
    },
    DeleteTag(String),
    AddRemote {
        name: String,
        url: String,
    },
    RemoveRemote(String),
    AddGuiTool {
        tool: GuiTool,
        global: bool,
    },
    RemoveGuiTool(String),
    AbortMerge,
    RenameBranch {
        old: String,
        new: String,
    },
    ResetHard,
    DatabaseStatistics,
    DatabaseCompress,
    DatabaseVerify,
    SaveOptions {
        options: GuiBehaviorOptions,
        global: bool,
        fonts: Option<(GuiFont, GuiFont)>,
    },
}

enum WorkerCompletion {
    Revert(RevertUndo),
    UndoRevert,
    Commit,
    ReapplyFonts,
    Output(String),
}

struct WorkerResult {
    result: io::Result<String>,
    refresh: bool,
    preview: Option<String>,
    completion: Option<WorkerCompletion>,
}

struct RefreshResult {
    generation: u64,
    include_history: bool,
    result: io::Result<RefreshData>,
}

struct RefreshData {
    snapshot: RepositorySnapshot,
    branches: Vec<String>,
    remotes: Vec<String>,
    remote_branches: Vec<String>,
    commits: Option<Vec<CommitSummary>>,
}

struct RemotePrompt {
    name: Handle,
    url: Handle,
    done: bool,
    values: Option<(String, String)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RevisionKind {
    Local,
    Tracking,
    Tag,
    Expression,
}

struct RevisionChoice {
    kind: RevisionKind,
    label: String,
    reference: String,
}

struct CheckoutPrompt {
    list: Handle,
    expression: Handle,
    kind: RevisionKind,
    choices: Vec<RevisionChoice>,
    visible: Vec<usize>,
    done: bool,
    value: Option<(RevisionKind, String)>,
}

struct RemoteDeletePrompt {
    branch_list: Handle,
    local_branch: Handle,
    safe: Handle,
    branches: Vec<String>,
    local_branches: Vec<String>,
    done: bool,
    values: Option<RemoteDeleteValues>,
}

struct RemoteDeleteValues {
    branches: Vec<String>,
    merged_into: Option<String>,
}

struct TagPrompt {
    target: Handle,
    message: Handle,
    signed: Handle,
    done: bool,
    values: Option<TagPromptValues>,
}

struct TagPromptValues {
    target: String,
    message: String,
    signed: bool,
}

struct ToolPrompt {
    args: Handle,
    revision: Handle,
    has_revision: bool,
    done: bool,
    values: Option<ToolPromptValues>,
    revisions: Vec<String>,
}

struct ToolPromptValues {
    args: String,
    revision: String,
}

struct AddToolPrompt {
    name: Handle,
    command: Handle,
    global: Handle,
    confirm: Handle,
    needs_file: Handle,
    no_console: Handle,
    no_rescan: Handle,
    arg_prompt: Handle,
    rev_prompt: Handle,
    done: bool,
    values: Option<(GuiTool, bool)>,
}

struct PushPrompt {
    branch_list: Handle,
    remote: Handle,
    url: Handle,
    thin: Handle,
    tags: Handle,
    force: Handle,
    branches: Vec<String>,
    remotes: Vec<String>,
    done: bool,
    values: Option<PushValues>,
}

struct PushValues {
    destination: String,
    branches: Vec<String>,
    thin: bool,
    tags: bool,
    force_with_lease: bool,
}

struct OptionsPrompt {
    prune: Handle,
    trust_mtime: Handle,
    warn_detached: Handle,
    whole_file: Handle,
    context: Handle,
    show_untracked: Handle,
    autosize: Handle,
    textconv: Handle,
    user_name: Handle,
    user_email: Handle,
    merge_tool: Handle,
    diff_opts: Handle,
    browser: Handle,
    branch_template: Handle,
    spelling: Handle,
    commit_width: Handle,
    merge_summary: Handle,
    merge_verbosity: Handle,
    merge_diffstat: Handle,
    global: Handle,
    ui_font_family: Handle,
    ui_font_size: Handle,
    diff_font_family: Handle,
    diff_font_size: Handle,
    fonts: (GuiFont, GuiFont),
    repository_values: GuiBehaviorOptions,
    global_values: Option<GuiBehaviorOptions>,
    showing_global: bool,
    done: bool,
    values: Option<OptionsResult>,
}

struct OptionsResult {
    options: GuiBehaviorOptions,
    global: bool,
    fonts: (GuiFont, GuiFont),
}

impl OptionsPrompt {
    fn read_fonts(&self) -> Result<(GuiFont, GuiFont), String> {
        let read = |family: Handle, size: Handle, label: &str, current: &GuiFont| {
            let font = GuiFont {
                family: get_text(family).trim().to_owned(),
                size: get_text(size)
                    .trim()
                    .parse::<i16>()
                    .map_err(|_| format!("{label} size must be a whole number."))?,
                ..current.clone()
            };
            font.validate()
                .map(|()| font)
                .map_err(|_| format!("{label} needs a family and a size from 6 through 72."))
        };
        Ok((
            read(
                self.ui_font_family,
                self.ui_font_size,
                "Main font",
                &self.fonts.0,
            )?,
            read(
                self.diff_font_family,
                self.diff_font_size,
                "Diff/Console font",
                &self.fonts.1,
            )?,
        ))
    }
    fn read_controls(&self) -> Result<GuiBehaviorOptions, String> {
        let checked = |handle| unsafe { SendMessageW(handle, BM_GETCHECK, 0, 0) == BST_CHECKED };
        let number = |handle, label: &str, minimum: u8, maximum: u8| {
            get_text(handle)
                .trim()
                .parse::<u8>()
                .ok()
                .filter(|value| (minimum..=maximum).contains(value))
                .ok_or_else(|| {
                    format!("{label} must be a number from {minimum} through {maximum}.")
                })
        };
        Ok(GuiBehaviorOptions {
            prune_during_fetch: checked(self.prune),
            trust_modification_time: checked(self.trust_mtime),
            warn_detached_commit: checked(self.warn_detached),
            diff_context_lines: number(self.context, "Diff context", 0, 99)?,
            diff_whole_file: checked(self.whole_file),
            show_untracked: checked(self.show_untracked),
            autosize_file_lists: checked(self.autosize),
            textconv: checked(self.textconv),
            user_name: get_text(self.user_name).trim().to_owned(),
            user_email: get_text(self.user_email).trim().to_owned(),
            merge_tool: get_text(self.merge_tool).trim().to_owned(),
            diff_opts: get_text(self.diff_opts).trim().to_owned(),
            browser_command: get_text(self.browser).trim().to_owned(),
            new_branch_template: get_text(self.branch_template).trim().to_owned(),
            spelling_dictionary: get_text(self.spelling).trim().to_owned(),
            commit_message_width: number(self.commit_width, "Commit width", 0, 99)?,
            merge_summary: checked(self.merge_summary),
            merge_verbosity: number(self.merge_verbosity, "Merge verbosity", 1, 5)?,
            merge_diffstat: checked(self.merge_diffstat),
        })
    }

    fn write_controls(&self, options: &GuiBehaviorOptions) {
        for (control, checked) in [
            (self.prune, options.prune_during_fetch),
            (self.trust_mtime, options.trust_modification_time),
            (self.warn_detached, options.warn_detached_commit),
            (self.whole_file, options.diff_whole_file),
            (self.show_untracked, options.show_untracked),
            (self.autosize, options.autosize_file_lists),
            (self.textconv, options.textconv),
            (self.merge_summary, options.merge_summary),
            (self.merge_diffstat, options.merge_diffstat),
        ] {
            unsafe { SendMessageW(control, BM_SETCHECK, usize::from(checked), 0) };
        }
        for (control, text) in [
            (self.context, options.diff_context_lines.to_string()),
            (self.user_name, options.user_name.clone()),
            (self.user_email, options.user_email.clone()),
            (self.merge_tool, options.merge_tool.clone()),
            (self.diff_opts, options.diff_opts.clone()),
            (self.browser, options.browser_command.clone()),
            (self.branch_template, options.new_branch_template.clone()),
            (self.spelling, options.spelling_dictionary.clone()),
            (self.commit_width, options.commit_message_width.to_string()),
            (self.merge_verbosity, options.merge_verbosity.to_string()),
        ] {
            set_text(control, &text);
        }
    }
}

struct BrowserPrompt {
    repository: Repository,
    revision: Handle,
    filter: Handle,
    file_list: Handle,
    preview: Handle,
    committed: bool,
    files: Vec<BrowserFile>,
    visible_files: Vec<usize>,
    blame: Vec<BlameLine>,
    worker: Option<Receiver<BrowserWorkerResult>>,
    worker_generation: u64,
    done: bool,
}

enum BrowserWorkerResult {
    Files {
        generation: u64,
        committed: bool,
        result: io::Result<Vec<BrowserFile>>,
    },
    Text {
        generation: u64,
        result: io::Result<String>,
    },
    Blame {
        generation: u64,
        result: io::Result<Vec<BlameLine>>,
    },
    Submodule {
        generation: u64,
        repository: io::Result<Repository>,
    },
}

#[derive(Clone)]
struct BrowserFile {
    path: PathBuf,
    committed: Option<TreeFile>,
    is_submodule: bool,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDpiForWindow(window: Handle) -> u32;
    fn CreateWindowExW(
        extended_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        parameter: *mut c_void,
    ) -> Handle;
    fn DefWindowProcW(window: Handle, message: u32, wparam: usize, lparam: isize) -> isize;
    fn DestroyWindow(window: Handle) -> i32;
    fn DispatchMessageW(message: *const Message) -> isize;
    fn EnableWindow(window: Handle, enable: i32) -> i32;
    fn GetMessageW(message: *mut Message, window: Handle, min: u32, max: u32) -> i32;
    fn GetKeyState(key: i32) -> i16;
    fn GetModuleHandleW(module_name: *const u16) -> Handle;
    fn GetWindowRect(window: Handle, rect: *mut Rect) -> i32;
    fn GetClientRect(window: Handle, rect: *mut Rect) -> i32;
    fn IsZoomed(window: Handle) -> i32;
    fn IsDialogMessageW(dialog: Handle, message: *const Message) -> i32;
    fn SetProcessDpiAwarenessContext(context: *mut c_void) -> i32;
    fn MessageBoxW(window: Handle, text: *const u16, caption: *const u16, kind: u32) -> i32;
    fn GetWindowTextLengthW(window: Handle) -> i32;
    fn GetWindowTextW(window: Handle, text: *mut u16, max_count: i32) -> i32;
    fn GetWindowLongPtrW(window: Handle, index: i32) -> isize;
    fn MoveWindow(window: Handle, x: i32, y: i32, width: i32, height: i32, repaint: i32) -> i32;
    fn PostMessageW(window: Handle, message: u32, wparam: usize, lparam: isize) -> i32;
    fn PostQuitMessage(exit_code: i32);
    fn RegisterClassW(window_class: *const WindowClassW) -> u16;
    fn SendMessageW(window: Handle, message: u32, wparam: usize, lparam: isize) -> isize;
    fn SetCapture(window: Handle) -> Handle;
    fn ReleaseCapture() -> i32;
    fn LoadCursorW(instance: Handle, cursor: *const u16) -> Handle;
    fn SetCursor(cursor: Handle) -> Handle;
    fn SetWindowLongPtrW(window: Handle, index: i32, value: isize) -> isize;
    fn ShowWindow(window: Handle, command: i32) -> i32;
    fn UpdateWindow(window: Handle) -> i32;
    fn TranslateMessage(message: *const Message) -> i32;
    fn GetSysColorBrush(index: i32) -> Handle;
    fn FillRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn InvalidateRect(window: Handle, rect: *const Rect, erase: i32) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn ScreenToClient(window: Handle, point: *mut Point) -> i32;
    fn OpenClipboard(window: Handle) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, memory: Handle) -> Handle;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(filename: *const u16) -> Handle;
    fn GlobalAlloc(flags: u32, bytes: usize) -> Handle;
    fn GlobalLock(memory: Handle) -> *mut c_void;
    fn GlobalUnlock(memory: Handle) -> i32;
    fn GlobalFree(memory: Handle) -> Handle;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        charset: u32,
        output_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face: *const u16,
    ) -> Handle;
    fn CreateSolidBrush(color: u32) -> Handle;
    fn DeleteObject(object: Handle) -> i32;
    fn SelectObject(dc: Handle, object: Handle) -> Handle;
    fn GetTextExtentPoint32W(dc: Handle, text: *const u16, length: i32, size: *mut Point) -> i32;
    fn RoundRect(
        dc: Handle,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> i32;
    fn TextOutW(dc: Handle, x: i32, y: i32, text: *const u16, length: i32) -> i32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn SetBkColor(dc: Handle, color: u32) -> u32;
    fn SetTextColor(dc: Handle, color: u32) -> u32;
}

pub fn show_error(message: &str) {
    let message = wide(message);
    let caption = wide("Git GUI Rust");
    unsafe { MessageBoxW(null_mut(), message.as_ptr(), caption.as_ptr(), 0x0010) };
}

#[derive(Debug, Eq, PartialEq)]
pub struct RunOptions {
    repository_path: Option<PathBuf>,
    pub citool: bool,
    pub amend: bool,
}

pub fn parse_run_options(
    arguments: impl IntoIterator<Item = OsString>,
) -> Result<RunOptions, String> {
    let mut arguments = arguments.into_iter();
    let Some(first) = arguments.next() else {
        return Ok(RunOptions {
            repository_path: None,
            citool: false,
            amend: false,
        });
    };
    if first.as_os_str() != OsStr::new("citool") {
        if arguments.next().is_some() {
            return Err("Git GUI Rust accepts at most one repository path.".to_owned());
        }
        return Ok(RunOptions {
            repository_path: Some(PathBuf::from(first)),
            citool: false,
            amend: false,
        });
    }
    let mut path = None;
    let mut amend = false;
    for argument in arguments {
        if argument.as_os_str() == OsStr::new("--amend") {
            if amend {
                return Err("citool accepts --amend only once.".to_owned());
            }
            amend = true;
        } else if argument.to_string_lossy().starts_with('-') {
            return Err(format!(
                "Unsupported citool option '{}'.",
                argument.to_string_lossy()
            ));
        } else if path.replace(PathBuf::from(argument)).is_some() {
            return Err("citool accepts at most one repository path.".to_owned());
        }
    }
    Ok(RunOptions {
        repository_path: path,
        citool: true,
        amend,
    })
}

pub fn run(options: RunOptions) -> io::Result<bool> {
    const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 as *mut c_void);
    }
    let repository = Repository::open(match options.repository_path {
        Some(path) => path,
        None => std::env::current_dir()?,
    })?;
    let app = Box::new(RefCell::new(App {
        repository,
        branches: Vec::new(),
        remote_branches: Vec::new(),
        current_head: String::new(),
        commits: Vec::new(),
        merge_in_progress: false,
        upstream: None,
        remotes: Vec::new(),
        tags: Vec::new(),
        gui_tools: Vec::new(),
        tool_menu: null_mut(),
        statuses: Vec::new(),
        staged_indices: Vec::new(),
        unstaged_indices: Vec::new(),
        staged_label: null_mut(),
        staged_list: null_mut(),
        unstaged_label: null_mut(),
        unstaged_list: null_mut(),
        branch_list: null_mut(),
        branch_name: null_mut(),
        history_label: null_mut(),
        history_list: null_mut(),
        diff_view: null_mut(),
        status_text: null_mut(),
        commit_message: null_mut(),
        amend_check: null_mut(),
        selected_file: None,
        diff_search: String::new(),
        window_was_focused: false,
        window_focused: None,
        worker: None,
        worker_token: None,
        worker_cancellable: false,
        refresh_receiver: None,
        refresh_generation: 0,
        last_revert: None,
        diff_options: DiffOptions::default(),
        pane_geometry: None,
        pane_drag: None,
        pane_bounds: None,
        fonts: None,
        staged_header_brush: null_mut(),
        unstaged_header_brush: null_mut(),
        diff_header_brush: null_mut(),
        citool: options.citool,
        citool_amend: options.amend,
        citool_committed: false,
    }));
    let saved_geometry = if options.citool {
        None
    } else {
        app.borrow().repository.gui_window_geometry()?
    };
    if !options.citool {
        let pane_geometry = app.borrow().repository.gui_pane_geometry()?;
        app.borrow_mut().pane_geometry = pane_geometry;
    }
    let saved_maximized = !options.citool && app.borrow().repository.gui_window_maximized()?;

    unsafe {
        LoadLibraryW(wide("Msftedit.dll").as_ptr());
        let instance = GetModuleHandleW(null());
        let class_name = wide("GitGuiRustWindow");
        let window_class = WindowClassW {
            style: 0x0001 | 0x0002,
            window_proc: Some(window_proc),
            class_extra: 0,
            window_extra: 0,
            instance,
            icon: null_mut(),
            cursor: null_mut(),
            background: GetSysColorBrush(5),
            menu_name: null(),
            class_name: class_name.as_ptr(),
        };

        if RegisterClassW(&window_class) == 0 {
            return Err(io::Error::last_os_error());
        }
        register_prompt_class(instance)?;
        register_tag_prompt_class(instance)?;
        register_tool_prompt_class(instance)?;
        register_checkout_prompt_class(instance)?;
        register_rename_branch_prompt_class(instance)?;
        register_options_prompt_class(instance)?;
        register_browser_prompt_class(instance)?;
        register_remote_delete_prompt_class(instance)?;
        register_add_tool_prompt_class(instance)?;
        register_push_prompt_class(instance)?;

        let title = wide(&main_window_title(app.borrow().repository.root()));
        let window = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            saved_geometry.map_or(100, |geometry| geometry.x),
            saved_geometry.map_or(100, |geometry| geometry.y),
            saved_geometry.map_or(1600, |geometry| geometry.width),
            saved_geometry.map_or(800, |geometry| geometry.height),
            null_mut(),
            null_mut(),
            instance,
            (&*app as *const RefCell<App>).cast_mut().cast(),
        );
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }

        ShowWindow(window, if saved_maximized { 3 } else { SW_SHOW });
        UpdateWindow(window);

        let mut message = std::mem::MaybeUninit::<Message>::uninit();
        loop {
            let result = GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0);
            if result == 0 {
                break;
            }
            if result == -1 {
                return Err(io::Error::last_os_error());
            }
            let message = message.assume_init_ref();
            if IsDialogMessageW(root_window(message.window), message) != 0 {
                continue;
            }
            if message.message == WM_KEYDOWN {
                let root = root_window(message.window);
                if !root.is_null() {
                    let app = GetWindowLongPtrW(root, GWLP_USERDATA) as *mut RefCell<App>;
                    if !app.is_null()
                        && let Ok(mut state) = (&*app).try_borrow_mut()
                    {
                        if GetKeyState(VK_CONTROL) < 0
                            && let Some(command) = win32_shortcut_command(message.wparam, true)
                        {
                            handle_shortcut(&mut state, command);
                            continue;
                        }
                        if message.wparam == VK_F7 {
                            search_diff(&state, GetKeyState(VK_SHIFT) < 0);
                            continue;
                        }
                        if GetKeyState(VK_CONTROL) >= 0
                            && matches!(message.wparam, VK_SPACE | VK_RETURN)
                            && handle_file_list_shortcut(&mut state, message.window)
                        {
                            continue;
                        }
                    }
                }
                TranslateMessage(message);
                DispatchMessageW(message);
            }
        }

        Ok(!app.borrow().citool || app.borrow().citool_committed)
    }
}

fn win32_shortcut_command(key: usize, control: bool) -> Option<u16> {
    if !control {
        return None;
    }
    match key {
        VK_R => Some(ID_REFRESH),
        VK_S => Some(ID_SIGN_OFF),
        VK_RETURN => Some(ID_COMMIT),
        VK_F => Some(ID_DIFF_SEARCH_COMMAND),
        _ => None,
    }
}

fn file_list_shortcut_action(key: usize, control: bool, staged: bool) -> Option<bool> {
    if control || !matches!(key, VK_SPACE | VK_RETURN) {
        return None;
    }
    Some(!staged)
}

unsafe fn handle_shortcut(app: &mut App, command: u16) {
    match command {
        ID_REFRESH => unsafe { refresh(app) },
        ID_SIGN_OFF => unsafe { sign_off(app) },
        ID_COMMIT => unsafe { commit_changes(app) },
        ID_DIFF_SEARCH_COMMAND => unsafe { prompt_diff_search(app) },
        _ => {}
    }
}

unsafe fn handle_file_list_shortcut(app: &mut App, focused: Handle) -> bool {
    let staged = if focused == app.staged_list {
        true
    } else if focused == app.unstaged_list {
        false
    } else {
        return false;
    };
    unsafe { select_file(app, staged) };
    let command = if staged { ID_UNSTAGE } else { ID_STAGE };
    if unsafe { IsWindowEnabled(control_by_id(app, command)) } == 0 {
        return true;
    }
    let stage = file_list_shortcut_action(VK_SPACE, false, staged).unwrap_or(!staged);
    unsafe { change_index(app, stage) };
    true
}

unsafe fn prompt_diff_search(app: &mut App) {
    let parent = unsafe { GetParent(app.diff_view) };
    let value =
        unsafe { named_value_prompt(parent, Vec::new(), "Find in Diff", "Search text", "Find") };
    match value {
        Ok(Some((_, query))) if !query.trim().is_empty() => {
            app.diff_search = query;
            unsafe { search_diff(app, false) };
        }
        Ok(_) => {}
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn search_diff(app: &App, previous: bool) {
    if app.diff_search.is_empty() {
        set_text(app.status_text, "Press Ctrl+F to search the diff.");
        return;
    }
    let text = get_text(app.diff_view).replace("\r\n", "\n");
    let folded_text = text.to_lowercase();
    let folded_query = app.diff_search.to_lowercase();
    if folded_query.is_empty() {
        return;
    }
    let matches = folded_text
        .match_indices(&folded_query)
        .map(|(offset, value)| (offset, value.len()))
        .collect::<Vec<_>>();
    if matches.is_empty() {
        set_text(app.status_text, "No diff matches found.");
        return;
    }
    let mut caret = 0i32;
    unsafe { SendMessageW(app.diff_view, EM_GETSEL, &mut caret as *mut i32 as usize, 0) };
    let caret_bytes = utf16_to_byte_offset(&text, caret.max(0) as usize);
    let index = if previous {
        matches
            .iter()
            .rposition(|(offset, _)| *offset < caret_bytes)
            .unwrap_or(matches.len() - 1)
    } else {
        matches
            .iter()
            .position(|(offset, _)| *offset > caret_bytes)
            .unwrap_or(0)
    };
    let (start, length) = matches[index];
    let start_utf16 = text[..start].encode_utf16().count();
    let end_utf16 = start_utf16 + text[start..start + length].encode_utf16().count();
    unsafe {
        SendMessageW(app.diff_view, EM_SETSEL, start_utf16, end_utf16 as isize);
    }
    set_text(
        app.status_text,
        &format!("Diff match {} of {}.", index + 1, matches.len()),
    );
}

fn utf16_to_byte_offset(text: &str, utf16_offset: usize) -> usize {
    let mut count = 0;
    for (byte, character) in text.char_indices() {
        if count >= utf16_offset {
            return byte;
        }
        count += character.len_utf16();
    }
    text.len()
}

unsafe fn root_window(mut window: Handle) -> Handle {
    loop {
        let parent = unsafe { GetParent(window) };
        if parent.is_null() {
            return window;
        }
        window = parent;
    }
}

unsafe fn register_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustRemotePrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(remote_prompt_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: null_mut(),
        cursor: null_mut(),
        background: unsafe { GetSysColorBrush(5) },
        menu_name: null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe fn register_tag_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustTagPrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(tag_prompt_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: null_mut(),
        cursor: null_mut(),
        background: unsafe { GetSysColorBrush(5) },
        menu_name: null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe fn register_tool_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustToolPrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(tool_prompt_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: null_mut(),
        cursor: null_mut(),
        background: unsafe { GetSysColorBrush(5) },
        menu_name: null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe fn register_options_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustOptionsPrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(options_prompt_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: null_mut(),
        cursor: null_mut(),
        background: unsafe { GetSysColorBrush(5) },
        menu_name: null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe fn register_checkout_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustCheckoutPrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(checkout_prompt_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: null_mut(),
        cursor: null_mut(),
        background: unsafe { GetSysColorBrush(5) },
        menu_name: null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe fn register_rename_branch_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustRenameBranchPrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(rename_branch_prompt_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: null_mut(),
        cursor: null_mut(),
        background: unsafe { GetSysColorBrush(5) },
        menu_name: null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe fn register_browser_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustFileBrowser");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(browser_prompt_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: null_mut(),
        cursor: null_mut(),
        background: unsafe { GetSysColorBrush(5) },
        menu_name: null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe fn register_remote_delete_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustRemoteDeletePrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(remote_delete_prompt_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: null_mut(),
        cursor: null_mut(),
        background: unsafe { GetSysColorBrush(5) },
        menu_name: null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe fn register_add_tool_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustAddToolPrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(add_tool_prompt_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: null_mut(),
        cursor: null_mut(),
        background: unsafe { GetSysColorBrush(5) },
        menu_name: null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe fn register_push_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustPushPrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(push_prompt_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: null_mut(),
        cursor: null_mut(),
        background: unsafe { GetSysColorBrush(5) },
        menu_name: null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

unsafe extern "system" fn push_prompt_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_CREATE {
        let create = unsafe { &*(lparam as *const CreateStructW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.create_params as isize) };
        return 0;
    }
    let prompt = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<PushPrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if notification != BN_CLICKED || !matches!(id, PUSH_OK | PUSH_CANCEL) {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            if id == PUSH_CANCEL {
                state.done = true;
                unsafe { DestroyWindow(window) };
                return 0;
            }
            let count = unsafe { SendMessageW(state.branch_list, LB_GETSELCOUNT, 0, 0) };
            let Some(branches) = selected_push_branches(&state, count) else {
                let text = wide("Select at least one branch to push.");
                let caption = wide("Push Branches");
                unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0010) };
                return 0;
            };
            let url = get_text(state.url).trim().to_owned();
            let selected_remote = unsafe { SendMessageW(state.remote, CB_GETCURSEL, 0, 0) };
            let destination = if url.is_empty() {
                usize::try_from(selected_remote)
                    .ok()
                    .and_then(|index| state.remotes.get(index))
                    .cloned()
                    .unwrap_or_default()
            } else {
                url
            };
            if destination.is_empty() {
                let text = wide("Select a remote or enter an arbitrary location.");
                let caption = wide("Push Branches");
                unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0010) };
                return 0;
            }
            let checked =
                |handle| unsafe { SendMessageW(handle, BM_GETCHECK, 0, 0) == BST_CHECKED };
            state.values = Some(PushValues {
                destination,
                branches,
                thin: checked(state.thin),
                tags: checked(state.tags),
                force_with_lease: checked(state.force),
            });
            state.done = true;
            unsafe { DestroyWindow(window) };
        }
        WM_CLOSE => {
            if let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() {
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

fn selected_push_branches(prompt: &PushPrompt, count: isize) -> Option<Vec<String>> {
    let count = usize::try_from(count).ok()?;
    if count == 0 {
        return None;
    }
    let mut indices = vec![0i32; count];
    let selected = unsafe {
        SendMessageW(
            prompt.branch_list,
            LB_GETSELITEMS,
            count,
            indices.as_mut_ptr() as isize,
        )
    };
    if selected < 0 || selected as usize != count {
        return None;
    }
    indices
        .into_iter()
        .map(|index| {
            usize::try_from(index)
                .ok()
                .and_then(|index| prompt.branches.get(index))
                .cloned()
        })
        .collect()
}

unsafe extern "system" fn add_tool_prompt_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_CREATE {
        let create = unsafe { &*(lparam as *const CreateStructW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.create_params as isize) };
        return 0;
    }
    let prompt = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<AddToolPrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if notification != BN_CLICKED || !matches!(id, TOOL_ADD_OK | TOOL_ADD_CANCEL) {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            if id == TOOL_ADD_CANCEL {
                state.done = true;
                unsafe { DestroyWindow(window) };
                return 0;
            }
            let name = get_text(state.name).trim().to_owned();
            let command = get_text(state.command).trim().to_owned();
            if name.is_empty() || command.is_empty() {
                let text = wide("Enter a tool name and command.");
                let caption = wide("Add Tool");
                unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0010) };
                return 0;
            }
            let checked =
                |control| unsafe { SendMessageW(control, BM_GETCHECK, 0, 0) == BST_CHECKED };
            state.values = Some((
                GuiTool {
                    name,
                    command,
                    title: None,
                    prompt: None,
                    confirm: checked(state.confirm),
                    needs_file: checked(state.needs_file),
                    no_console: checked(state.no_console),
                    no_rescan: checked(state.no_rescan),
                    arg_prompt: checked(state.arg_prompt).then(|| "Arguments".to_owned()),
                    rev_prompt: checked(state.rev_prompt).then(|| "Revision".to_owned()),
                    rev_unmerged: false,
                },
                checked(state.global),
            ));
            state.done = true;
            unsafe { DestroyWindow(window) };
        }
        WM_CLOSE => {
            if let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() {
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

unsafe extern "system" fn remote_delete_prompt_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_CREATE {
        let create = unsafe { &*(lparam as *const CreateStructW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.create_params as isize) };
        return 0;
    }
    let prompt =
        unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<RemoteDeletePrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if !matches!(id, REMOTE_DELETE_OK | REMOTE_DELETE_CANCEL) || notification != BN_CLICKED
            {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            if id == REMOTE_DELETE_CANCEL {
                state.done = true;
                unsafe { DestroyWindow(window) };
                return 0;
            }
            let selection_count = unsafe { SendMessageW(state.branch_list, LB_GETSELCOUNT, 0, 0) };
            let Some(branches) = remote_delete_selection(&state, selection_count) else {
                let text = wide("Select at least one remote branch.");
                let caption = wide("Delete Remote Branches");
                unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0010) };
                return 0;
            };
            let merged_into =
                if unsafe { SendMessageW(state.safe, BM_GETCHECK, 0, 0) == BST_CHECKED } {
                    let selected = unsafe { SendMessageW(state.local_branch, CB_GETCURSEL, 0, 0) };
                    let Some(branch) = usize::try_from(selected)
                        .ok()
                        .and_then(|index| state.local_branches.get(index))
                        .cloned()
                    else {
                        let text = wide("Select the local branch used for the merged-into check.");
                        let caption = wide("Delete Remote Branches");
                        unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0010) };
                        return 0;
                    };
                    Some(branch)
                } else {
                    None
                };
            state.values = Some(RemoteDeleteValues {
                branches,
                merged_into,
            });
            state.done = true;
            unsafe { DestroyWindow(window) };
        }
        WM_CLOSE => {
            if let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() {
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

fn remote_delete_selection(
    prompt: &RemoteDeletePrompt,
    selection_count: isize,
) -> Option<Vec<String>> {
    let count = usize::try_from(selection_count).ok()?;
    if count == 0 {
        return None;
    }
    let mut indices = vec![0i32; count];
    let selected = unsafe {
        SendMessageW(
            prompt.branch_list,
            LB_GETSELITEMS,
            count,
            indices.as_mut_ptr() as isize,
        )
    };
    if selected < 0 || selected as usize != count {
        return None;
    }
    indices
        .into_iter()
        .map(|index| {
            usize::try_from(index)
                .ok()
                .and_then(|index| prompt.branches.get(index))
                .cloned()
        })
        .collect()
}

unsafe extern "system" fn browser_prompt_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_CREATE {
        let create = unsafe { &*(lparam as *const CreateStructW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.create_params as isize) };
        return 0;
    }
    let prompt = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<BrowserPrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if lparam == 0 && id >= TOOL_MENU_COMMAND_BASE {
                // Dynamic Tools menu command; handled by the WM_COMMAND branch below.
            } else {
                let handled = match id {
                    BROWSER_LOAD_COMMITTED
                    | BROWSER_LOAD_WORKTREE
                    | BROWSER_BLAME
                    | BROWSER_SHOW_CONTENTS
                    | BROWSER_BLAME_PARENT
                    | BROWSER_BLAME_HISTORY
                    | BROWSER_COMMIT_DETAIL
                    | BROWSER_OPEN_SUBMODULE
                    | BROWSER_CLOSE => notification == BN_CLICKED,
                    BROWSER_FILE_LIST => notification == LBN_SELCHANGE,
                    BROWSER_FILTER => notification == EN_CHANGE,
                    _ => false,
                };
                if !handled {
                    return 0;
                }
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            match id {
                BROWSER_LOAD_COMMITTED => load_browser_files(&mut state, true, window),
                BROWSER_LOAD_WORKTREE => load_browser_files(&mut state, false, window),
                BROWSER_FILE_LIST => show_browser_file(&mut state),
                BROWSER_SHOW_CONTENTS => show_browser_file(&mut state),
                BROWSER_BLAME => show_browser_blame(&mut state),
                BROWSER_BLAME_PARENT => show_browser_blame_parent(&mut state),
                BROWSER_BLAME_HISTORY => show_browser_blame_history(&mut state),
                BROWSER_COMMIT_DETAIL => show_browser_commit_detail(&mut state),
                BROWSER_OPEN_SUBMODULE => open_browser_submodule(&mut state, window),
                BROWSER_FILTER => filter_browser_files(&mut state),
                BROWSER_CLOSE => {
                    state.done = true;
                    unsafe { DestroyWindow(window) };
                }
                _ => {}
            }
        }
        WM_SIZE => resize_browser_prompt(window, lparam),
        WM_APP_WORKER => {
            if let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() {
                handle_browser_worker(&mut state, window);
            }
        }
        WM_CLOSE => {
            if let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() {
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

unsafe extern "system" fn options_prompt_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_CREATE {
        let create = unsafe { &*(lparam as *const CreateStructW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.create_params as isize) };
        return 0;
    }
    let prompt = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<OptionsPrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if notification != BN_CLICKED {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            match id {
                OPTIONS_SAVE => match state
                    .read_controls()
                    .and_then(|values| state.read_fonts().map(|fonts| (values, fonts)))
                {
                    Ok((options, fonts)) => {
                        let global = state.showing_global;
                        state.values = Some(OptionsResult {
                            options,
                            global,
                            fonts,
                        });
                        state.done = true;
                        unsafe { DestroyWindow(window) };
                    }
                    Err(error) => {
                        let text = wide(&error);
                        let caption = wide("Options");
                        unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0010) };
                    }
                },
                OPTIONS_GLOBAL => {
                    let global =
                        unsafe { SendMessageW(state.global, BM_GETCHECK, 0, 0) } == BST_CHECKED;
                    if global == state.showing_global {
                        return 0;
                    }
                    if global && state.global_values.is_none() {
                        unsafe { SendMessageW(state.global, BM_SETCHECK, 0, 0) };
                        return 0;
                    }
                    // Keep edits made in the scope being left; invalid edits revert to saved values.
                    if let Ok(edited) = state.read_controls() {
                        if state.showing_global {
                            state.global_values = Some(edited);
                        } else {
                            state.repository_values = edited;
                        }
                    }
                    let next = if global {
                        state
                            .global_values
                            .clone()
                            .unwrap_or_else(|| state.repository_values.clone())
                    } else {
                        state.repository_values.clone()
                    };
                    state.write_controls(&next);
                    state.showing_global = global;
                    set_text(
                        window,
                        if global {
                            "Global Options (All Repositories)"
                        } else {
                            "Repository Options"
                        },
                    );
                }
                OPTIONS_CANCEL => {
                    state.done = true;
                    unsafe { DestroyWindow(window) };
                }
                _ => {}
            }
        }
        WM_CLOSE => {
            if let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() {
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

fn populate_checkout_list(state: &mut CheckoutPrompt) {
    unsafe { SendMessageW(state.list, LB_RESETCONTENT, 0, 0) };
    state.visible.clear();
    if state.kind == RevisionKind::Expression {
        unsafe { EnableWindow(state.list, 0) };
        return;
    }
    unsafe { EnableWindow(state.list, 1) };
    for (index, choice) in state.choices.iter().enumerate() {
        if choice.kind == state.kind {
            let label = wide(&choice.label);
            unsafe { SendMessageW(state.list, LB_ADDSTRING, 0, label.as_ptr() as isize) };
            state.visible.push(index);
        }
    }
    if !state.visible.is_empty() {
        unsafe { SendMessageW(state.list, LB_SETCURSEL, 0, 0) };
    }
}

unsafe extern "system" fn checkout_prompt_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_CREATE {
        let create = unsafe { &*(lparam as *const CreateStructW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.create_params as isize) };
        return 0;
    }
    let prompt =
        unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<CheckoutPrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            if ((wparam >> 16) & 0xffff) as u16 != BN_CLICKED {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            let kind = match id {
                CHECKOUT_LOCAL => Some(RevisionKind::Local),
                CHECKOUT_TRACKING => Some(RevisionKind::Tracking),
                CHECKOUT_TAG => Some(RevisionKind::Tag),
                CHECKOUT_EXPRESSION => Some(RevisionKind::Expression),
                _ => None,
            };
            if let Some(kind) = kind {
                state.kind = kind;
                unsafe {
                    EnableWindow(
                        state.expression,
                        i32::from(kind == RevisionKind::Expression),
                    )
                };
                populate_checkout_list(&mut state);
                return 0;
            }
            match id {
                CHECKOUT_OK => {
                    let value = if state.kind == RevisionKind::Expression {
                        let value = get_text(state.expression).trim().to_owned();
                        if value.is_empty() {
                            let text = wide("Enter a revision expression.");
                            let caption = wide("Checkout Branch");
                            unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0010) };
                            return 0;
                        }
                        Some((RevisionKind::Expression, value))
                    } else {
                        let selected = unsafe { SendMessageW(state.list, LB_GETCURSEL, 0, 0) };
                        usize::try_from(selected)
                            .ok()
                            .and_then(|index| state.visible.get(index))
                            .and_then(|index| state.choices.get(*index))
                            .map(|choice| (choice.kind, choice.reference.clone()))
                    };
                    if let Some(value) = value {
                        state.value = Some(value);
                        state.done = true;
                        unsafe { DestroyWindow(window) };
                    } else {
                        let text = wide("Select a revision first.");
                        let caption = wide("Checkout Branch");
                        unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0010) };
                    }
                }
                CHECKOUT_CANCEL => {
                    state.done = true;
                    unsafe { DestroyWindow(window) };
                }
                _ => {}
            }
        }
        WM_CLOSE => {
            if let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() {
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

unsafe extern "system" fn rename_branch_prompt_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_CREATE {
        let create = unsafe { &*(lparam as *const CreateStructW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.create_params as isize) };
        return 0;
    }
    let prompt =
        unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<RenameBranchPrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            if ((wparam >> 16) & 0xffff) as u16 != BN_CLICKED {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            if id == RENAME_CANCEL {
                state.done = true;
                unsafe { DestroyWindow(window) };
                return 0;
            }
            if id != RENAME_OK {
                return 0;
            }
            let selected = unsafe { SendMessageW(state.old, CB_GETCURSEL, 0, 0) };
            let old = usize::try_from(selected)
                .ok()
                .and_then(|index| state.branches.get(index))
                .cloned();
            let new = get_text(state.new).trim().to_owned();
            let error = old.as_ref().and_then(|old| {
                (new.is_empty() || new == *old).then_some("Enter a new branch name.")
            });
            if let Some(error) = error {
                let text = wide(error);
                let caption = wide("Rename Branch");
                unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0010) };
                return 0;
            }
            if let Some(old) = old {
                state.values = Some((old, new));
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        WM_CLOSE => {
            if let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() {
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

unsafe extern "system" fn tool_prompt_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_CREATE {
        let create = unsafe { &*(lparam as *const CreateStructW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.create_params as isize) };
        return 0;
    }
    let prompt = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<ToolPrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if notification != BN_CLICKED {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            match id {
                TOOL_PROMPT_OK => {
                    let args = if state.args.is_null() {
                        String::new()
                    } else {
                        get_text(state.args)
                    };
                    let revision = if state.revision.is_null() {
                        String::new()
                    } else {
                        normalize_tool_revision_value(get_text(state.revision).trim())
                    };
                    if state.has_revision && revision.is_empty() {
                        let text = wide("Select or enter a revision.");
                        let caption = wide("Run Tool");
                        unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0010) };
                    } else {
                        state.values = Some(ToolPromptValues { args, revision });
                        state.done = true;
                        unsafe { DestroyWindow(window) };
                    }
                }
                TOOL_PROMPT_CANCEL => {
                    state.done = true;
                    unsafe { DestroyWindow(window) };
                }
                _ => {}
            }
        }
        WM_CLOSE => {
            if let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() {
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

unsafe extern "system" fn tag_prompt_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_CREATE {
        let create = unsafe { &*(lparam as *const CreateStructW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.create_params as isize) };
        return 0;
    }
    let prompt = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<TagPrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if notification != BN_CLICKED {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            match id {
                TAG_PROMPT_OK => {
                    let target = get_text(state.target).trim().to_owned();
                    let message = get_text(state.message).trim().to_owned();
                    let signed =
                        unsafe { SendMessageW(state.signed, BM_GETCHECK, 0, 0) } == BST_CHECKED;
                    if let Err(error) = validate_tag_prompt_values(&target, &message, signed) {
                        let text = wide(&error.to_string());
                        let caption = wide(if signed {
                            "Create Signed Tag"
                        } else {
                            "Create Tag"
                        });
                        unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0010) };
                    } else {
                        state.values = Some(TagPromptValues {
                            target,
                            message,
                            signed,
                        });
                        state.done = true;
                        unsafe { DestroyWindow(window) };
                    }
                }
                TAG_PROMPT_CANCEL => {
                    state.done = true;
                    unsafe { DestroyWindow(window) };
                }
                _ => {}
            }
        }
        WM_CLOSE => {
            if let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() {
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

unsafe extern "system" fn remote_prompt_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_CREATE {
        let create = unsafe { &*(lparam as *const CreateStructW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.create_params as isize) };
        return 0;
    }
    let prompt = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<RemotePrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if notification != BN_CLICKED {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            match id {
                PROMPT_OK => {
                    let name = get_text(state.name).trim().to_owned();
                    let url = get_text(state.url).trim().to_owned();
                    if name.is_empty() || url.is_empty() {
                        let text = wide("Enter both a remote name and URL or local path.");
                        let caption = wide("Add Remote");
                        unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0010) };
                    } else {
                        state.values = Some((name, url));
                        state.done = true;
                        unsafe { DestroyWindow(window) };
                    }
                }
                PROMPT_CANCEL => {
                    state.done = true;
                    unsafe { DestroyWindow(window) };
                }
                _ => {}
            }
        }
        WM_CLOSE => {
            if let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() {
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

unsafe extern "system" fn window_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if message == WM_CREATE {
        let create = unsafe { &*(lparam as *const CreateStructW) };
        let app = create.create_params.cast::<RefCell<App>>();
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, app as isize) };
        let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
            return -1;
        };
        unsafe { create_controls(window, &mut state, create.instance) };
        return 0;
    }

    if message == WM_COMMAND {
        let id = (wparam & 0xffff) as u16;
        let notification = ((wparam >> 16) & 0xffff) as u16;
        let handled = match id {
            ID_REFRESH
            | ID_STAGE
            | ID_UNSTAGE
            | ID_COMMIT
            | ID_STAGE_ALL
            | ID_UNSTAGE_ALL
            | ID_SWITCH_BRANCH
            | ID_AMEND_CHECK
            | ID_CREATE_BRANCH
            | ID_DELETE_BRANCH
            | ID_ABORT_MERGE
            | ID_MERGE_BRANCH
            | ID_SIGN_OFF
            | ID_FETCH
            | ID_PULL
            | ID_PUSH
            | ID_SET_UPSTREAM
            | ID_PRUNE
            | ID_FORCE_WITH_LEASE
            | ID_CANCEL_OPERATION
            | ID_EXPLORE
            | ID_GIT_BASH
            | ID_VISUALIZE_CURRENT
            | ID_VISUALIZE_ALL
            | ID_STAGE_HUNK
            | ID_STAGE_LINE
            | ID_REVERT_HUNK
            | ID_REVERT_LINE
            | ID_UNDO_REVERT
            | ID_CREATE_TAG
            | ID_DELETE_TAG
            | ID_PUSH_TAG
            | ID_DELETE_REMOTE_TAG
            | ID_RUN_TOOL
            | ID_BLAME
            | ID_REMOVE_REMOTE
            | ID_ADD_REMOTE
            | ID_OPTIONS
            | ID_DELETE_REMOTE_BRANCH
            | ID_USE_OURS
            | ID_USE_THEIRS
            | ID_MARK_RESOLVED
            | ID_SHOW_BASE
            | ID_MERGE_TOOL
            | ID_ADD_TOOL
            | ID_REMOVE_TOOL
            | ID_DISCARD
            | ID_QUIT
            | ID_ABOUT
            | ID_EDIT_UNDO
            | ID_EDIT_CUT
            | ID_EDIT_COPY
            | ID_EDIT_PASTE
            | ID_EDIT_DELETE
            | ID_EDIT_SELECT_ALL
            | ID_CHECKOUT_REVISION
            | ID_RENAME_BRANCH
            | ID_RESET_BRANCH
            | ID_DATABASE_STATS
            | ID_DATABASE_COMPRESS
            | ID_DATABASE_VERIFY
            | ID_DIFF_NEXT
            | ID_DIFF_PREVIOUS
            | ID_PUSH_DIALOG => notification == BN_CLICKED,
            ID_BROWSE_FILES => notification == BN_CLICKED,
            ID_STAGED_LIST | ID_UNSTAGED_LIST | ID_HISTORY_LIST => {
                notification == LBN_SELCHANGE
                    || (notification == LBN_DBLCLK && !matches!(id, ID_HISTORY_LIST))
            }
            ID_BRANCH_LIST | ID_REMOTE_LIST | ID_TAG_LIST | ID_TOOL_LIST => {
                notification == CBN_SELCHANGE
            }
            ID_BRANCH_NAME | ID_TAG_NAME => notification == EN_CHANGE,
            _ => false,
        };
        if !handled {
            return 0;
        }
    }
    let app = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<App> };
    if app.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }

    match message {
        WM_ACTIVATE => {
            let focused = (wparam as u16) != 0;
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            if observe_window_focus(&mut state, focused) {
                unsafe { refresh(&mut state) };
            }
        }
        WM_SIZE => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            unsafe { resize_controls(&mut state, lparam) };
        }
        WM_DPICHANGED => {
            // Recreate DPI-scaled fonts, then accept Windows' suggested window rectangle.
            if let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() {
                unsafe { apply_app_fonts(&mut state) };
            }
            let suggested = unsafe { &*(lparam as *const Rect) };
            unsafe {
                SetWindowPos(
                    window,
                    null_mut(),
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    0x0004 | 0x0010,
                )
            };
            if let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() {
                unsafe { relayout(&mut state) };
            }
        }
        WM_LBUTTONDOWN => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            let (x, y) = mouse_position(lparam);
            let (Some(panes), Some(bounds)) = (state.pane_geometry, state.pane_bounds) else {
                return 0;
            };
            if let Some(drag) = pane_drag_at(x, y, panes, bounds) {
                state.pane_drag = Some(drag);
                unsafe { SetCapture(window) };
                set_pane_cursor(drag);
            }
        }
        WM_MOUSEMOVE => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            let (x, y) = mouse_position(lparam);
            let mut rect = Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if unsafe { GetClientRect(window, &mut rect) } == 0 {
                return 0;
            }
            let (Some(panes), Some(bounds)) = (state.pane_geometry, state.pane_bounds) else {
                return 0;
            };
            if let Some(drag) = state.pane_drag {
                state.pane_geometry = Some(dragged_pane_geometry(panes, drag, x, y, bounds));
                unsafe { resize_controls_pixels(&mut state, rect.right, rect.bottom) };
                set_pane_cursor(drag);
            } else if let Some(drag) = pane_drag_at(x, y, panes, bounds) {
                set_pane_cursor(drag);
            }
        }
        WM_LBUTTONUP => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            if state.pane_drag.take().is_some() {
                unsafe { ReleaseCapture() };
            }
        }
        WM_CONTEXTMENU => {
            let control = wparam as Handle;
            let kind = if control == unsafe { GetDlgItem(window, i32::from(ID_DIFF)) } {
                Some(ContextMenuKind::Diff)
            } else if control == unsafe { GetDlgItem(window, i32::from(ID_STAGED_LIST)) }
                || control == unsafe { GetDlgItem(window, i32::from(ID_UNSTAGED_LIST)) }
            {
                Some(ContextMenuKind::File)
            } else {
                None
            };
            if let Some(kind) = kind {
                let mut point = Point {
                    x: lparam as u16 as i16 as i32,
                    y: ((lparam as u64 >> 16) as u16 as i16) as i32,
                };
                if point.x == -1 || point.y == -1 {
                    unsafe { GetCursorPos(&mut point) };
                }
                let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                    return 0;
                };
                if matches!(kind, ContextMenuKind::File) {
                    let mut client = point;
                    unsafe { ScreenToClient(control, &mut client) };
                    let packed = (client.x as u16 as usize) | ((client.y as u16 as usize) << 16);
                    let result =
                        unsafe { SendMessageW(control, LB_ITEMFROMPOINT, packed, 0) } as isize;
                    let row = result as u32 & 0xffff;
                    if result >= 0 && (result as u32 & 0x1_0000) == 0 {
                        let staged = control == state.staged_list;
                        unsafe {
                            SendMessageW(control, LB_SETCURSEL, row as usize, 0);
                            select_file(&mut state, staged);
                        }
                    }
                }
                unsafe { show_context_menu(window, &mut state, kind, point.x, point.y) };
                return 0;
            }
        }
        WM_COMMAND => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            let id = (wparam & 0xffff) as u16;
            if lparam == 0 {
                if id >= TOOL_MENU_COMMAND_BASE {
                    let index = usize::from(id - TOOL_MENU_COMMAND_BASE);
                    if let Some(tool) = state.gui_tools.get(index).cloned() {
                        unsafe { run_gui_tool_value(&mut state, tool) };
                    }
                    return 0;
                }
                // Menu command: honor the backing control's enabled state, and toggle
                // the Amend checkbox itself, since only a real click toggles it.
                let control = unsafe { control_by_id(&state, id) };
                if !control.is_null() && unsafe { IsWindowEnabled(control) } == 0 {
                    return 0;
                }
                match id {
                    ID_QUIT => {
                        unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
                        return 0;
                    }
                    ID_ABOUT => {
                        let text = wide(&about_text());
                        let caption = wide("About Git GUI Rust");
                        unsafe { MessageBoxW(window, text.as_ptr(), caption.as_ptr(), 0x0040) };
                        return 0;
                    }
                    ID_EDIT_UNDO..=ID_EDIT_SELECT_ALL => {
                        unsafe { edit_focused_control(id) };
                        return 0;
                    }
                    ID_AMEND_CHECK => {
                        let checked =
                            unsafe { SendMessageW(control, BM_GETCHECK, 0, 0) } == BST_CHECKED;
                        unsafe { SendMessageW(control, BM_SETCHECK, usize::from(!checked), 0) };
                    }
                    ID_CHECKOUT_REVISION => unsafe { show_checkout_revision(&mut state) },
                    ID_RENAME_BRANCH => unsafe { rename_branch(&mut state) },
                    ID_RESET_BRANCH => unsafe { reset_branch(&mut state) },
                    ID_DATABASE_STATS => unsafe {
                        start_local_mutation(&mut state, LocalMutation::DatabaseStatistics)
                    },
                    ID_DATABASE_COMPRESS => unsafe {
                        start_local_mutation(&mut state, LocalMutation::DatabaseCompress)
                    },
                    ID_DATABASE_VERIFY => unsafe {
                        start_local_mutation(&mut state, LocalMutation::DatabaseVerify)
                    },
                    _ => {}
                }
            }
            unsafe { handle_command(&mut state, wparam) };
        }
        WM_DRAWITEM => {
            let draw = unsafe { &*(lparam as *const DrawItemStruct) };
            if matches!(draw.control_id as u16, ID_STAGED_LIST | ID_UNSTAGED_LIST)
                && let Ok(state) = (unsafe { &*app }).try_borrow()
            {
                unsafe { draw_file_list_item(&state, draw) };
                return 1;
            }
        }
        WM_INITMENUPOPUP => {
            if let Ok(state) = (unsafe { &*app }).try_borrow() {
                unsafe { sync_menu_popup(&state, wparam as Handle) };
            }
        }
        WM_APP_RELAYOUT => {
            if let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() {
                unsafe { relayout(&mut state) };
            }
        }
        WM_APP_WORKER => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            unsafe { handle_worker_result(&mut state) };
        }
        WM_APP_REFRESH => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            if wparam == state.refresh_generation as usize {
                unsafe { handle_refresh_result(&mut state) };
            }
        }
        WM_APP_GUTTER => {
            let Ok(state) = (unsafe { &*app }).try_borrow() else {
                return 0;
            };
            unsafe { sync_diff_gutter(&state) };
        }
        WM_CTLCOLORSTATIC => {
            let Ok(state) = (unsafe { &*app }).try_borrow() else {
                return unsafe { DefWindowProcW(window, message, wparam, lparam) };
            };
            let control = lparam as Handle;
            let (staged_color, unstaged_color) = main_window_header_colors();
            let diff_header_color = main_window_diff_header_color();
            let (brush, color) = if control == state.staged_label {
                (state.staged_header_brush, staged_color)
            } else if control == state.unstaged_label {
                (state.unstaged_header_brush, unstaged_color)
            } else if control == unsafe { control_by_id(&state, ID_DIFF_HEADER_STATUS) }
                || control == unsafe { control_by_id(&state, ID_DIFF_HEADER_PATH) }
            {
                (state.diff_header_brush, diff_header_color)
            } else {
                return unsafe { DefWindowProcW(window, message, wparam, lparam) };
            };
            unsafe {
                SetBkColor(wparam as Handle, color);
                SetTextColor(wparam as Handle, 0);
            }
            if !brush.is_null() {
                return brush as isize;
            }
        }
        WM_DESTROY => {
            if let Ok(state) = (unsafe { &*app }).try_borrow()
                && let Some(token) = &state.worker_token
            {
                token.cancel();
            }
            if let Ok(state) = (unsafe { &*app }).try_borrow() {
                if !state.citool {
                    let maximized = unsafe { IsZoomed(window) } != 0;
                    if maximized {
                        unsafe { ShowWindow(window, 9) };
                    }
                    let mut rect = Rect {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    if unsafe { GetWindowRect(window, &mut rect) } != 0 {
                        let geometry = GuiWindowGeometry {
                            x: rect.left,
                            y: rect.top,
                            width: rect.right - rect.left,
                            height: rect.bottom - rect.top,
                        };
                        let panes = state.pane_geometry;
                        if let Err(error) = state
                            .repository
                            .save_gui_window_state(geometry, maximized, panes)
                        {
                            set_text(state.status_text, &error.to_string());
                        }
                        for brush in [
                            state.staged_header_brush,
                            state.unstaged_header_brush,
                            state.diff_header_brush,
                        ] {
                            if !brush.is_null() {
                                unsafe { DeleteObject(brush) };
                            }
                        }
                    }
                    if let Err(error) = state
                        .repository
                        .save_commit_draft_backup(&get_text(state.commit_message))
                    {
                        set_text(state.status_text, &error.to_string());
                    }
                }
            }
            unsafe { PostQuitMessage(0) };
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

unsafe fn create_controls(window: Handle, app: &mut App, instance: Handle) {
    let (branch_label, staged_label, unstaged_label) = main_window_labels();
    let (staged_color, unstaged_color) = main_window_header_colors();
    app.staged_header_brush = unsafe { CreateSolidBrush(staged_color) };
    app.unstaged_header_brush = unsafe { CreateSolidBrush(unstaged_color) };
    app.diff_header_brush = unsafe { CreateSolidBrush(main_window_diff_header_color()) };
    let _branch_label = unsafe {
        create_control(
            window,
            "STATIC",
            branch_label,
            WS_CHILD | WS_VISIBLE,
            8,
            8,
            48,
            28,
            instance,
            ID_BRANCH_LABEL,
        )
    };
    app.branch_list = unsafe {
        create_control(
            window,
            "COMBOBOX",
            "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST,
            60,
            8,
            300,
            240,
            instance,
            ID_BRANCH_LIST,
        )
    };
    let _switch_branch = unsafe {
        create_control(
            window,
            "BUTTON",
            "Switch Branch",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            368,
            8,
            120,
            28,
            instance,
            ID_SWITCH_BRANCH,
        )
    };
    app.branch_name = unsafe {
        create_control(
            window,
            "EDIT",
            "",
            WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
            500,
            8,
            508,
            28,
            instance,
            ID_BRANCH_NAME,
        )
    };
    let _options = unsafe {
        create_control(
            window,
            "BUTTON",
            "Options...",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            1016,
            8,
            80,
            28,
            instance,
            ID_OPTIONS,
        )
    };
    let _browse_files = unsafe {
        create_control(
            window,
            "BUTTON",
            "Browse Files...",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            936,
            116,
            108,
            20,
            instance,
            ID_BROWSE_FILES,
        )
    };
    let _create_branch = unsafe {
        create_control(
            window,
            "BUTTON",
            "Create & Switch",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            1104,
            8,
            140,
            28,
            instance,
            ID_CREATE_BRANCH,
        )
    };
    let _delete_branch = unsafe {
        create_control(
            window,
            "BUTTON",
            "Delete",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            1248,
            8,
            64,
            28,
            instance,
            ID_DELETE_BRANCH,
        )
    };
    let _remote_label = unsafe {
        create_control(
            window,
            "STATIC",
            "Remote",
            WS_CHILD | WS_VISIBLE,
            8,
            44,
            48,
            28,
            instance,
            ID_REMOTE_LABEL,
        )
    };
    let remote_list = unsafe {
        create_control(
            window,
            "COMBOBOX",
            "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST,
            60,
            44,
            190,
            240,
            instance,
            ID_REMOTE_LIST,
        )
    };
    for (id, text, x, width) in [
        (ID_FETCH, "Fetch", 258, 68),
        (ID_PULL, "Pull", 334, 68),
        (ID_PUSH_DIALOG, "Push...", 410, 68),
        (ID_CANCEL_OPERATION, "Cancel", 814, 76),
        (ID_EXPLORE, "Explore", 898, 78),
        (ID_GIT_BASH, "Git Bash", 984, 86),
        (ID_VISUALIZE_CURRENT, "This History", 1078, 92),
        (ID_VISUALIZE_ALL, "All History", 1178, 92),
    ] {
        let _ = unsafe {
            create_control(
                window,
                "BUTTON",
                text,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                x,
                44,
                width,
                28,
                instance,
                id,
            )
        };
    }
    let _add_remote = unsafe {
        create_control(
            window,
            "BUTTON",
            "Add Remote",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            894,
            80,
            110,
            28,
            instance,
            ID_ADD_REMOTE,
        )
    };
    let _prune = unsafe {
        create_control(
            window,
            "BUTTON",
            "Prune",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
            486,
            44,
            72,
            28,
            instance,
            ID_PRUNE,
        )
    };
    let _set_upstream = unsafe {
        create_control(
            window,
            "BUTTON",
            "Set Upstream",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
            566,
            44,
            116,
            28,
            instance,
            ID_SET_UPSTREAM,
        )
    };
    let _force_with_lease = unsafe {
        create_control(
            window,
            "BUTTON",
            "Force w/ lease",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
            690,
            44,
            116,
            28,
            instance,
            ID_FORCE_WITH_LEASE,
        )
    };
    debug_assert!(!remote_list.is_null());
    let _tag_label = unsafe {
        create_control(
            window,
            "STATIC",
            "Tags",
            WS_CHILD | WS_VISIBLE,
            8,
            80,
            48,
            28,
            instance,
            ID_TAGS_LABEL,
        )
    };
    let _tag_list = unsafe {
        create_control(
            window,
            "COMBOBOX",
            "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST,
            60,
            80,
            170,
            240,
            instance,
            ID_TAG_LIST,
        )
    };
    let _tag_name = unsafe {
        create_control(
            window,
            "EDIT",
            "",
            WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
            238,
            80,
            140,
            28,
            instance,
            ID_TAG_NAME,
        )
    };
    for (id, text, x, width) in [
        (ID_CREATE_TAG, "Create Tag", 386, 90),
        (ID_DELETE_TAG, "Delete", 484, 80),
        (ID_PUSH_TAG, "Push Tag", 572, 86),
        (ID_DELETE_REMOTE_TAG, "Delete Remote", 666, 112),
    ] {
        let _ = unsafe {
            create_control(
                window,
                "BUTTON",
                text,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                x,
                80,
                width,
                28,
                instance,
                id,
            )
        };
    }
    let _tool_label = unsafe {
        create_control(
            window,
            "STATIC",
            "Tool",
            WS_CHILD | WS_VISIBLE,
            1254,
            80,
            30,
            28,
            instance,
            ID_TOOL_LABEL,
        )
    };
    let _tool_list = unsafe {
        create_control(
            window,
            "COMBOBOX",
            "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST,
            1280,
            80,
            100,
            240,
            instance,
            ID_TOOL_LIST,
        )
    };
    let _run_tool = unsafe {
        create_control(
            window,
            "BUTTON",
            "Run Tool",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            1388,
            80,
            44,
            28,
            instance,
            ID_RUN_TOOL,
        )
    };
    for (id, label, x, width) in [
        (ID_ADD_TOOL, "Add Tool", 1112, 62),
        (ID_REMOVE_TOOL, "Remove", 1182, 64),
    ] {
        let _ = unsafe {
            create_control(
                window,
                "BUTTON",
                label,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                x,
                80,
                width,
                28,
                instance,
                id,
            )
        };
    }
    let _remove_remote = unsafe {
        create_control(
            window,
            "BUTTON",
            "Remove Remote",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            786,
            80,
            100,
            28,
            instance,
            ID_REMOVE_REMOTE,
        )
    };
    let _delete_remote_branch = unsafe {
        create_control(
            window,
            "BUTTON",
            "Delete Branch...",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            1008,
            80,
            96,
            28,
            instance,
            ID_DELETE_REMOTE_BRANCH,
        )
    };
    app.staged_label = unsafe {
        create_control(
            window,
            "STATIC",
            staged_label,
            WS_CHILD | WS_VISIBLE,
            8,
            116,
            340,
            20,
            instance,
            ID_STAGED_LABEL,
        )
    };
    app.staged_list = unsafe {
        create_control(
            window,
            "LISTBOX",
            "",
            WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_VSCROLL
                | WS_TABSTOP
                | LBS_NOTIFY
                | LBS_NOINTEGRALHEIGHT
                | LBS_HASSTRINGS
                | LBS_OWNERDRAWFIXED,
            8,
            138,
            340,
            250,
            instance,
            ID_STAGED_LIST,
        )
    };
    app.unstaged_label = unsafe {
        create_control(
            window,
            "STATIC",
            unstaged_label,
            WS_CHILD | WS_VISIBLE,
            8,
            402,
            340,
            20,
            instance,
            ID_UNSTAGED_LABEL,
        )
    };
    app.unstaged_list = unsafe {
        create_control(
            window,
            "LISTBOX",
            "",
            WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_VSCROLL
                | WS_TABSTOP
                | LBS_NOTIFY
                | LBS_NOINTEGRALHEIGHT
                | LBS_HASSTRINGS
                | LBS_OWNERDRAWFIXED,
            8,
            424,
            340,
            270,
            instance,
            ID_UNSTAGED_LIST,
        )
    };
    app.history_label = unsafe {
        create_control(
            window,
            "STATIC",
            "Recent Commits",
            WS_CHILD | WS_VISIBLE,
            356,
            116,
            660,
            20,
            instance,
            ID_HISTORY_LABEL,
        )
    };
    let _merge_branch = unsafe {
        create_control(
            window,
            "BUTTON",
            "Merge Branch",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            776,
            116,
            112,
            20,
            instance,
            ID_MERGE_BRANCH,
        )
    };
    let _abort_merge = unsafe {
        create_control(
            window,
            "BUTTON",
            "Abort Merge",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            900,
            116,
            128,
            20,
            instance,
            ID_ABORT_MERGE,
        )
    };
    app.history_list = unsafe {
        create_control(
            window,
            "LISTBOX",
            "",
            WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_VSCROLL
                | WS_TABSTOP
                | LBS_NOTIFY
                | LBS_NOINTEGRALHEIGHT,
            356,
            138,
            660,
            140,
            instance,
            ID_HISTORY_LIST,
        )
    };
    for (id, text, index) in [
        (ID_STAGE_HUNK, "Stage Hunk", 0),
        (ID_STAGE_LINE, "Stage Line", 1),
        (ID_REVERT_HUNK, "Revert Hunk", 2),
        (ID_REVERT_LINE, "Revert Line", 3),
        (ID_UNDO_REVERT, "Undo Revert", 4),
    ] {
        let _ = unsafe {
            create_control(
                window,
                "BUTTON",
                text,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                384 + index * 96,
                116,
                90,
                20,
                instance,
                id,
            )
        };
    }
    let _blame = unsafe {
        create_control(
            window,
            "BUTTON",
            "Blame HEAD",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            944,
            116,
            92,
            20,
            instance,
            ID_BLAME,
        )
    };
    for (id, text, index) in [
        (ID_USE_OURS, "Use Ours", 0),
        (ID_USE_THEIRS, "Use Theirs", 1),
        (ID_MARK_RESOLVED, "Mark Resolved", 2),
        (ID_SHOW_BASE, "Show Base", 3),
        (ID_MERGE_TOOL, "Merge Tool", 4),
    ] {
        let _ = unsafe {
            create_control(
                window,
                "BUTTON",
                text,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                1048 + index * 76,
                116,
                72,
                20,
                instance,
                id,
            )
        };
    }
    app.diff_view = unsafe {
        create_control(
            window,
            "RICHEDIT50W",
            "",
            WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_VSCROLL
                | WS_HSCROLL
                | ES_MULTILINE
                | ES_AUTOVSCROLL
                | ES_AUTOHSCROLL
                | ES_READONLY,
            356,
            288,
            660,
            366,
            instance,
            ID_DIFF,
        )
    };
    unsafe { SendMessageW(app.diff_view, EM_EXLIMITTEXT, 0, 16 * 1024 * 1024) };
    let gutter = unsafe {
        create_control(
            window,
            "EDIT",
            "",
            WS_CHILD | WS_VISIBLE | ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY,
            356,
            288,
            72,
            366,
            instance,
            ID_DIFF_GUTTER,
        )
    };
    unsafe {
        SetWindowSubclass(
            app.diff_view,
            Some(diff_view_subclass_proc),
            usize::from(ID_DIFF_GUTTER),
            0,
        );
    }
    debug_assert!(!gutter.is_null());
    let map = unsafe {
        create_control(
            window,
            "STATIC",
            "",
            WS_CHILD | WS_VISIBLE | SS_NOTIFY,
            344,
            288,
            10,
            366,
            instance,
            ID_DIFF_MAP,
        )
    };
    unsafe {
        SetWindowSubclass(
            map,
            Some(diff_map_subclass_proc),
            usize::from(ID_DIFF_MAP),
            0,
        );
    }
    for (id, text, x, width) in [
        (ID_DIFF_HEADER_STATUS, "File:", 356, 44),
        (ID_DIFF_HEADER_PATH, "", 400, 400),
        (ID_DIFF_NEXT, "Next Change", 810, 100),
        (ID_DIFF_PREVIOUS, "Previous Change", 704, 100),
    ] {
        let class = if matches!(id, ID_DIFF_NEXT | ID_DIFF_PREVIOUS) {
            "BUTTON"
        } else {
            "STATIC"
        };
        let style = if class == "BUTTON" {
            WS_CHILD | WS_VISIBLE | WS_TABSTOP
        } else {
            WS_CHILD | WS_VISIBLE
        };
        let control =
            unsafe { create_control(window, class, text, style, x, 268, width, 20, instance, id) };
        if id == ID_DIFF_HEADER_PATH {
            unsafe {
                SetWindowSubclass(
                    control,
                    Some(diff_header_subclass_proc),
                    usize::from(ID_DIFF_HEADER_PATH),
                    0,
                )
            };

            unsafe extern "system" fn diff_header_subclass_proc(
                window: Handle,
                message: u32,
                wparam: usize,
                lparam: isize,
                _subclass_id: usize,
                _reference_data: usize,
            ) -> isize {
                if matches!(message, WM_MBUTTONUP | WM_MBUTTONDBLCLK) {
                    let parent = unsafe { GetParent(window) };

                    let app =
                        unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) } as *mut RefCell<App>;
                    if !app.is_null()
                        && let Ok(state) = (unsafe { &*app }).try_borrow()
                    {
                        unsafe { copy_selected_file_path(&state, message == WM_MBUTTONDBLCLK) };
                        return 0;
                    }
                }
                unsafe { DefSubclassProc(window, message, wparam, lparam) }
            }
        }
    }
    let _refresh = unsafe {
        create_control(
            window,
            "BUTTON",
            "Refresh",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            8,
            600,
            92,
            28,
            instance,
            ID_REFRESH,
        )
    };
    let _stage = unsafe {
        create_control(
            window,
            "BUTTON",
            "Stage",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            108,
            600,
            92,
            28,
            instance,
            ID_STAGE,
        )
    };
    let _unstage = unsafe {
        create_control(
            window,
            "BUTTON",
            "Unstage",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            208,
            600,
            92,
            28,
            instance,
            ID_UNSTAGE,
        )
    };
    let _stage_all = unsafe {
        create_control(
            window,
            "BUTTON",
            stage_changed_label(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            308,
            600,
            96,
            28,
            instance,
            ID_STAGE_ALL,
        )
    };
    let _unstage_all = unsafe {
        create_control(
            window,
            "BUTTON",
            "Unstage All",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            412,
            600,
            112,
            28,
            instance,
            ID_UNSTAGE_ALL,
        )
    };
    let _discard = unsafe {
        create_control(
            window,
            "BUTTON",
            "Discard",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            532,
            600,
            72,
            28,
            instance,
            ID_DISCARD,
        )
    };
    let _sign_off = unsafe {
        create_control(
            window,
            "BUTTON",
            "Sign Off",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            612,
            600,
            84,
            28,
            instance,
            ID_SIGN_OFF,
        )
    };
    app.commit_message = unsafe {
        create_control(
            window,
            "EDIT",
            "",
            WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_TABSTOP
                | WS_VSCROLL
                | WS_HSCROLL
                | ES_MULTILINE
                | ES_AUTOVSCROLL
                | ES_AUTOHSCROLL
                | ES_WANTRETURN,
            612,
            580,
            130,
            48,
            instance,
            ID_COMMIT_MESSAGE,
        )
    };
    let _commit_label = unsafe {
        create_control(
            window,
            "STATIC",
            commit_message_label(),
            WS_CHILD | WS_VISIBLE,
            612,
            556,
            130,
            24,
            instance,
            ID_COMMIT_LABEL,
        )
    };
    app.amend_check = unsafe {
        create_control(
            window,
            "BUTTON",
            amend_label(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
            840,
            600,
            84,
            28,
            instance,
            ID_AMEND_CHECK,
        )
    };
    let _commit = unsafe {
        create_control(
            window,
            "BUTTON",
            "Commit",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            946,
            600,
            96,
            28,
            instance,
            ID_COMMIT,
        )
    };
    app.status_text = unsafe {
        create_control(
            window,
            "STATIC",
            "",
            WS_CHILD | WS_VISIBLE,
            8,
            636,
            1020,
            24,
            instance,
            ID_STATUS,
        )
    };
    let busy = unsafe {
        create_control(
            window,
            "msctls_progress32",
            "",
            WS_CHILD,
            8,
            636,
            180,
            8,
            instance,
            ID_BUSY_PROGRESS,
        )
    };
    unsafe { SendMessageW(busy, 0x040a, 1, 0) };

    app.tool_menu = unsafe { create_main_menu(window) };
    for id in MENU_ONLY_CONTROLS
        .into_iter()
        .chain(CONFLICT_CONTROLS)
        .chain(COMPACT_MENU_CONTROLS)
        .chain(INTERNAL_TOOLBAR_CONTROLS)
        .chain([ID_HISTORY_LABEL, ID_HISTORY_LIST])
    {
        unsafe { ShowWindow(control_by_id(app, id), 0) };
    }
    unsafe { apply_app_fonts(app) };
    unsafe { refresh(app) };
    if !app.citool_amend && unsafe { GetWindowTextLengthW(app.commit_message) } == 0 {
        match app.repository.load_commit_draft_backup() {
            Ok(Some(message)) => set_multiline_text(app.commit_message, &message),
            Ok(None) => {}
            Err(error) => set_text(app.status_text, &error.to_string()),
        }
    }
    if app.citool_amend {
        unsafe {
            SendMessageW(app.amend_check, BM_SETCHECK, 1, 0);
            toggle_amend(app);
        }
    }
}

unsafe extern "system" fn diff_view_subclass_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
    _subclass_id: usize,
    _reference_data: usize,
) -> isize {
    let result = unsafe { DefSubclassProc(window, message, wparam, lparam) };
    if matches!(message, 0x0115 | WM_KEYDOWN | 0x020a) {
        let parent = unsafe { GetParent(window) };
        unsafe { PostMessageW(parent, WM_APP_GUTTER, 0, 0) };
    }
    result
}

unsafe extern "system" fn diff_map_subclass_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
    _subclass_id: usize,
    _reference_data: usize,
) -> isize {
    let parent = unsafe { GetParent(window) };
    let app = unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) } as *mut RefCell<App>;
    if !app.is_null()
        && let Ok(state) = (unsafe { &*app }).try_borrow()
    {
        match message {
            WM_PAINT => unsafe { draw_diff_map(window, &state) },
            WM_LBUTTONDOWN => {
                let y = ((lparam as u64 >> 16) as u16 as i16) as i32;
                if unsafe { activate_diff_map_position(&state, y) } {
                    return 0;
                }
            }
            _ => {}
        }
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

unsafe fn create_control(
    parent: Handle,
    class_name: &str,
    title: &str,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    instance: Handle,
    id: u16,
) -> Handle {
    let class_name = wide(class_name);
    let title = wide(title);
    unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            x,
            y,
            width,
            height,
            parent,
            id as usize as Handle,
            instance,
            null_mut(),
        )
    }
}

fn mouse_position(lparam: isize) -> (i32, i32) {
    (
        (lparam as u16 as i16) as i32,
        ((lparam as u64 >> 16) as u16 as i16) as i32,
    )
}

/// Font-derived spacing for the main window, in physical pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LayoutMetrics {
    line: i32,
    row: i32,
    label: i32,
    gap: i32,
}

impl LayoutMetrics {
    fn from_line_height(line: i32) -> Self {
        let line = line.max(8);
        Self {
            line,
            row: line + 12,
            label: line + 6,
            gap: (line / 2).max(4),
        }
    }

    /// Scales a length designed for the default 16-pixel UI text line.
    fn scale(self, value: i32) -> i32 {
        value * self.line / 16
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct LayoutRect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[derive(Clone, Copy, Debug)]
struct FlowItem {
    id: u16,
    width: i32,
    flex: bool,
    keep_with_next: bool,
}

impl FlowItem {
    fn fixed(id: u16, width: i32) -> Self {
        Self {
            id,
            width,
            flex: false,
            keep_with_next: false,
        }
    }
}

/// Divider positions from the last layout, used to hit-test and clamp pane dragging.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PaneBounds {
    header_top: i32,
    list_top: i32,
    content_bottom: i32,
    gap: i32,
    min_column: i32,
    max_column: i32,
    min_list: i32,
    max_staged: i32,
}

struct MainLayout {
    rects: Vec<(u16, LayoutRect)>,
    panes: GuiPaneGeometry,
    bounds: PaneBounds,
}

/// Places items left to right, wrapping before an item that would pass `right`.
/// Each line's spare width goes to its first flexible item. Returns the bottom edge.
fn flow_layout(
    items: &[FlowItem],
    left: i32,
    top: i32,
    right: i32,
    height: i32,
    gap: i32,
    rects: &mut Vec<(u16, LayoutRect)>,
) -> i32 {
    let available = (right - left).max(1);
    let mut lines: Vec<Vec<(FlowItem, i32)>> = vec![Vec::new()];
    let mut x = left;
    for (index, item) in items.iter().enumerate() {
        let width = item.width.clamp(0, available);
        let mut needed = width;
        if item.keep_with_next
            && let Some(next) = items.get(index + 1)
        {
            needed += gap + next.width.clamp(0, available);
        }
        if x > left && x + needed.min(available) > right {
            lines.push(Vec::new());
            x = left;
        }
        if let Some(line) = lines.last_mut() {
            line.push((*item, width));
        }
        x += width + gap;
    }
    let mut y = top;
    let mut bottom = top;
    for line in lines.iter().filter(|line| !line.is_empty()) {
        if bottom > top {
            y = bottom + gap;
        }
        let used = line.iter().map(|(_, width)| width).sum::<i32>() + gap * (line.len() as i32 - 1);
        let spare = (available - used).max(0);
        let flex = line.iter().position(|(item, _)| item.flex);
        let mut x = left;
        for (position, (item, width)) in line.iter().enumerate() {
            let width = width + if Some(position) == flex { spare } else { 0 };
            if item.id != 0 {
                rects.push((
                    item.id,
                    LayoutRect {
                        x,
                        y,
                        width,
                        height,
                    },
                ));
            }
            x += width + gap;
        }
        bottom = y + height;
    }
    bottom
}

/// Computes the compact, Tcl-style main window layout from measured control text.
fn main_layout(
    width: i32,
    height: i32,
    metrics: LayoutMetrics,
    panes: Option<GuiPaneGeometry>,
    text_width: &dyn Fn(u16) -> i32,
    shown: &dyn Fn(u16) -> bool,
) -> MainLayout {
    let m = metrics;
    let visible = |items: Vec<FlowItem>| -> Vec<FlowItem> {
        items
            .into_iter()
            .filter(|item| item.id == 0 || shown(item.id))
            .collect()
    };
    let button = |id| FlowItem::fixed(id, text_width(id) + m.line * 2);
    let compact = |id| FlowItem::fixed(id, text_width(id) + m.line);
    let check = |id| FlowItem::fixed(id, text_width(id) + m.line + m.gap);
    let label = |id| FlowItem {
        keep_with_next: true,
        ..FlowItem::fixed(id, text_width(id) + 4)
    };
    let fixed = |id, value| FlowItem::fixed(id, m.scale(value).min((width - 16) / 4));
    let left = 8;
    let right = (width - 8).max(left + 1);
    let mut rects = Vec::new();

    let toolbar = [
        vec![
            label(ID_BRANCH_LABEL),
            fixed(ID_BRANCH_LIST, 300),
            button(ID_SWITCH_BRANCH),
            FlowItem {
                flex: true,
                ..fixed(ID_BRANCH_NAME, 160)
            },
            button(ID_OPTIONS),
            button(ID_CREATE_BRANCH),
            button(ID_DELETE_BRANCH),
        ],
        vec![
            label(ID_REMOTE_LABEL),
            fixed(ID_REMOTE_LIST, 190),
            button(ID_FETCH),
            button(ID_PULL),
            check(ID_PRUNE),
            check(ID_SET_UPSTREAM),
            check(ID_FORCE_WITH_LEASE),
            button(ID_CANCEL_OPERATION),
            button(ID_EXPLORE),
            button(ID_GIT_BASH),
            button(ID_VISUALIZE_CURRENT),
            button(ID_VISUALIZE_ALL),
        ],
        vec![
            label(ID_TAGS_LABEL),
            fixed(ID_TAG_LIST, 170),
            fixed(ID_TAG_NAME, 140),
            button(ID_CREATE_TAG),
            button(ID_DELETE_TAG),
            button(ID_PUSH_TAG),
            button(ID_DELETE_REMOTE_TAG),
            button(ID_ADD_REMOTE),
            button(ID_REMOVE_REMOTE),
            button(ID_DELETE_REMOTE_BRANCH),
            label(ID_TOOL_LABEL),
            fixed(ID_TOOL_LIST, 140),
            button(ID_RUN_TOOL),
            button(ID_ADD_TOOL),
            button(ID_REMOVE_TOOL),
        ],
    ];
    let mut top = left;
    for row in toolbar.into_iter().map(visible) {
        if !row.is_empty() {
            top = flow_layout(&row, left, top, right, m.row, m.gap, &mut rects) + m.gap;
        }
    }
    let header_top = top;

    let min_column = 240.min(width / 2).max(80);
    let max_column = (width - m.scale(420)).clamp(min_column, m.scale(380).max(min_column));
    let file_column = panes
        .map(|panes| panes.file_column)
        .unwrap_or(width / 4)
        .clamp(min_column, max_column);
    let column_right = file_column - 8;
    let pane_left = file_column + 4;

    let status_y = (height - 8 - m.label).max(header_top);
    let bottom_buttons = visible(PRIMARY_ACTIONS.into_iter().map(button).collect());
    let buttons_width = bottom_buttons
        .iter()
        .map(|item| item.width)
        .max()
        .unwrap_or(m.scale(96))
        .clamp(112, 150);
    let buttons_right = left + buttons_width;
    let commit_left = buttons_right + m.gap;
    let compact_row = m.line;
    let compact_gap = (m.gap / 3).max(2);
    let band_height = (bottom_buttons.len() as i32 * compact_row
        + (bottom_buttons.len() as i32 - 1).max(0) * compact_gap)
        .max(m.line * 5 + 8);
    let band_top = (status_y - m.gap - band_height).max(header_top + m.label);
    for (index, item) in bottom_buttons.into_iter().enumerate() {
        rects.push((
            item.id,
            LayoutRect {
                x: left,
                y: band_top + index as i32 * (compact_row + compact_gap),
                width: buttons_width,
                height: compact_row,
            },
        ));
    }
    let amend_width = text_width(ID_AMEND_CHECK) + m.line + m.gap;
    rects.push((
        ID_COMMIT_LABEL,
        LayoutRect {
            x: commit_left,
            y: band_top - m.label,
            width: (right - commit_left - amend_width - m.gap).max(m.scale(80)),
            height: m.label,
        },
    ));
    rects.push((
        ID_COMMIT_MESSAGE,
        LayoutRect {
            x: commit_left,
            y: band_top,
            width: right - commit_left,
            height: band_height,
        },
    ));
    rects.push((
        ID_AMEND_CHECK,
        LayoutRect {
            x: (right - amend_width).max(commit_left),
            y: band_top - m.label,
            width: amend_width,
            height: m.label,
        },
    ));
    rects.push((
        ID_STATUS,
        LayoutRect {
            x: left,
            y: status_y,
            width: (right - left - m.scale(200)).max(m.scale(80)),
            height: m.label,
        },
    ));
    rects.push((
        ID_BUSY_PROGRESS,
        LayoutRect {
            x: right - m.scale(190),
            y: status_y + 3,
            width: m.scale(190),
            height: (m.label - 6).max(4),
        },
    ));
    let content_bottom = (band_top - m.label - m.gap).max(header_top + m.label);

    let list_width = (column_right - left).max(m.scale(40));
    let list_top = header_top + m.label + 2;
    let lists_space = content_bottom - list_top - (m.gap + m.label + 2);
    let min_list = m.row.min(lists_space / 2).max(1);
    let max_staged = (lists_space - min_list).max(min_list);
    let staged_height = panes
        .map(|panes| panes.staged_height)
        .unwrap_or(lists_space / 2)
        .clamp(min_list, max_staged);
    let staged_label_y = list_top + staged_height + m.gap;
    let staged_top = staged_label_y + m.label + 2;
    for (id, y, height) in [
        (ID_UNSTAGED_LABEL, header_top, m.label),
        (ID_UNSTAGED_LIST, list_top, staged_height),
        (ID_STAGED_LABEL, staged_label_y, m.label),
        (
            ID_STAGED_LIST,
            staged_top,
            (content_bottom - staged_top).max(1),
        ),
    ] {
        rects.push((
            id,
            LayoutRect {
                x: left,
                y,
                width: list_width,
                height,
            },
        ));
    }

    let header = visible(vec![
        FlowItem::fixed(ID_HISTORY_LABEL, text_width(ID_HISTORY_LABEL) + 4),
        compact(ID_STAGE_HUNK),
        compact(ID_STAGE_LINE),
        compact(ID_REVERT_HUNK),
        compact(ID_REVERT_LINE),
        compact(ID_UNDO_REVERT),
        compact(ID_BLAME),
        compact(ID_BROWSE_FILES),
        compact(ID_USE_OURS),
        compact(ID_USE_THEIRS),
        compact(ID_MARK_RESOLVED),
        compact(ID_SHOW_BASE),
        compact(ID_MERGE_TOOL),
        compact(ID_MERGE_BRANCH),
        compact(ID_ABORT_MERGE),
    ]);
    let header_bottom = if header.is_empty() {
        header_top
    } else {
        flow_layout(
            &header, pane_left, header_top, right, m.label, m.gap, &mut rects,
        )
    };
    let history_top = header_bottom + 2;
    let pane_width = (right - pane_left).max(m.scale(120));
    let available = content_bottom - history_top;
    let history_visible = shown(ID_HISTORY_LIST);
    let history_height = if history_visible {
        m.scale(140)
            .min(available / 3)
            .max(m.row.min((available - m.gap) / 2))
            .max(1)
    } else {
        0
    };
    let diff_header_top = history_top + history_height + if history_visible { m.gap } else { 0 };
    let diff_top = diff_header_top + m.label;
    for (id, x, width) in [
        (ID_DIFF_HEADER_STATUS, pane_left, m.scale(44)),
        (
            ID_DIFF_HEADER_PATH,
            pane_left + m.scale(44),
            (pane_width - m.scale(258)).max(m.scale(80)),
        ),
        (ID_DIFF_PREVIOUS, right - m.scale(214), m.scale(100)),
        (ID_DIFF_NEXT, right - m.scale(106), m.scale(100)),
    ] {
        rects.push((
            id,
            LayoutRect {
                x,
                y: diff_header_top,
                width,
                height: m.label,
            },
        ));
    }
    if history_visible {
        rects.push((
            ID_HISTORY_LIST,
            LayoutRect {
                x: pane_left,
                y: history_top,
                width: pane_width,
                height: history_height,
            },
        ));
    }
    let gutter_width = m.scale(72);
    let map_width = m.scale(12);
    rects.push((
        ID_DIFF_GUTTER,
        LayoutRect {
            x: pane_left,
            y: diff_top,
            width: gutter_width,
            height: (content_bottom - diff_top).max(1),
        },
    ));
    rects.push((
        ID_DIFF_MAP,
        LayoutRect {
            x: pane_left + gutter_width,
            y: diff_top,
            width: map_width,
            height: (content_bottom - diff_top).max(1),
        },
    ));
    rects.push((
        ID_DIFF,
        LayoutRect {
            x: pane_left + gutter_width + map_width,
            y: diff_top,
            width: pane_width - gutter_width - map_width,
            height: (content_bottom - diff_top).max(1),
        },
    ));

    // A combo box's window height includes its drop-down list.
    for (id, rect) in &mut rects {
        if matches!(
            *id,
            ID_BRANCH_LIST | ID_REMOTE_LIST | ID_TAG_LIST | ID_TOOL_LIST
        ) {
            rect.height += m.line * 12;
        }
    }
    MainLayout {
        rects,
        panes: GuiPaneGeometry {
            file_column,
            staged_height,
        },
        bounds: PaneBounds {
            header_top,
            list_top,
            content_bottom,
            gap: m.gap,
            min_column,
            max_column,
            min_list,
            max_staged,
        },
    }
}

fn pane_drag_at(x: i32, y: i32, panes: GuiPaneGeometry, bounds: PaneBounds) -> Option<PaneDrag> {
    let vertical =
        (panes.file_column - x).abs() <= 4 && y >= bounds.header_top && y <= bounds.content_bottom;
    if vertical {
        return Some(PaneDrag::FileColumn);
    }
    let divider = bounds.list_top + panes.staged_height;
    (y >= divider - 4 && y <= divider + bounds.gap && x >= 8 && x <= panes.file_column)
        .then_some(PaneDrag::StagedHeight)
}

fn dragged_pane_geometry(
    panes: GuiPaneGeometry,
    drag: PaneDrag,
    x: i32,
    y: i32,
    bounds: PaneBounds,
) -> GuiPaneGeometry {
    match drag {
        PaneDrag::FileColumn => GuiPaneGeometry {
            file_column: x.clamp(bounds.min_column, bounds.max_column),
            ..panes
        },
        PaneDrag::StagedHeight => GuiPaneGeometry {
            staged_height: (y - bounds.list_top).clamp(bounds.min_list, bounds.max_staged),
            ..panes
        },
    }
}

fn set_pane_cursor(drag: PaneDrag) {
    const IDC_SIZEWE: usize = 32644;
    const IDC_SIZENS: usize = 32645;
    let resource = match drag {
        PaneDrag::FileColumn => IDC_SIZEWE,
        PaneDrag::StagedHeight => IDC_SIZENS,
    };
    let cursor = unsafe { LoadCursorW(null_mut(), resource as *const u16) };
    if !cursor.is_null() {
        unsafe { SetCursor(cursor) };
    }
}

unsafe fn resize_controls(app: &mut App, dimensions: isize) {
    let width = (dimensions as u32 & 0xffff) as i32;
    let height = ((dimensions as u32 >> 16) & 0xffff) as i32;
    unsafe { resize_controls_pixels(app, width, height) };
}

/// Re-runs the layout for the current client area, e.g. after fonts or DPI change.
unsafe fn relayout(app: &mut App) {
    let window = unsafe { GetParent(app.staged_list) };
    let mut rect = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetClientRect(window, &mut rect) } != 0 && rect.right > 0 {
        unsafe { resize_controls_pixels(app, rect.right, rect.bottom) };
    }
}

unsafe fn resize_controls_pixels(app: &mut App, width: i32, height: i32) {
    let window = unsafe { GetParent(app.staged_list) };
    let font = app.fonts.as_ref().map_or(null_mut(), |fonts| fonts.ui);
    let dc = unsafe { GetDC(window) };
    if dc.is_null() {
        return;
    }
    let previous = if font.is_null() {
        null_mut()
    } else {
        unsafe { SelectObject(dc, font) }
    };
    let measure = |text: &str| {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut size = Point { x: 0, y: 0 };
        unsafe { GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size) };
        size
    };
    let metrics = LayoutMetrics::from_line_height(measure("Ag").y);
    let text_width = |id: u16| {
        let text = match id {
            // Reserve room for the longest refresh text so the header does not reflow.
            ID_HISTORY_LABEL => "Recent Commits (unavailable)".to_owned(),
            ID_STAGE_HUNK => "Unstage Hunk".to_owned(),
            ID_STAGE_LINE => "Unstage Lines".to_owned(),
            _ => get_text(unsafe { control_by_id(app, id) }).replace('&', ""),
        };
        measure(&text).x
    };
    // The control's own WS_VISIBLE bit, so layout works before the main window is shown.
    let shown = |id: u16| {
        let control = unsafe { control_by_id(app, id) };
        !control.is_null() && unsafe { GetWindowLongPtrW(control, -16) } as u32 & WS_VISIBLE != 0
    };
    let layout = main_layout(
        width,
        height,
        metrics,
        app.pane_geometry,
        &text_width,
        &shown,
    );
    for list in [app.staged_list, app.unstaged_list] {
        unsafe { SendMessageW(list, LB_SETITEMHEIGHT, 0, (metrics.line + 10) as isize) };
    }
    if !previous.is_null() {
        unsafe { SelectObject(dc, previous) };
    }
    unsafe { ReleaseDC(window, dc) };
    app.pane_geometry = Some(layout.panes);
    app.pane_bounds = Some(layout.bounds);
    for (id, rect) in layout.rects {
        let control = unsafe { control_by_id(app, id) };
        if !control.is_null() {
            unsafe { MoveWindow(control, rect.x, rect.y, rect.width, rect.height, 1) };
        }
    }
}

unsafe fn control_by_id(app: &App, id: u16) -> Handle {
    let parent = unsafe { GetParent(app.staged_list) };
    unsafe { GetDlgItem(parent, id as i32) }
}

/// Builds the Tcl-style menu bar. Items reuse toolbar command IDs, so menu commands
/// follow the same handlers and the enabled state of their (possibly hidden) controls.
fn main_menu_items() -> [(&'static str, &'static [(&'static str, u16)]); 9] {
    [
        (
            "&Repository",
            &[
                ("&Explore Working Copy", ID_EXPLORE),
                ("&Git Bash", ID_GIT_BASH),
                ("", 0),
                ("&Browse Branch Files...", ID_BROWSE_FILES),
                ("Bla&me Selected File", ID_BLAME),
                ("", 0),
                ("Visualize Current Branch's &History", ID_VISUALIZE_CURRENT),
                ("Visualize All Branch Hi&story", ID_VISUALIZE_ALL),
                ("", 0),
                ("Database &Statistics", ID_DATABASE_STATS),
                ("Compress &Database", ID_DATABASE_COMPRESS),
                ("&Verify Database", ID_DATABASE_VERIFY),
                ("", 0),
                ("&Quit", ID_QUIT),
            ],
        ),
        (
            "&Edit",
            &[
                ("&Undo", ID_EDIT_UNDO),
                ("", 0),
                ("Cu&t", ID_EDIT_CUT),
                ("&Copy", ID_EDIT_COPY),
                ("&Paste", ID_EDIT_PASTE),
                ("&Delete", ID_EDIT_DELETE),
                ("", 0),
                ("Select &All", ID_EDIT_SELECT_ALL),
                ("", 0),
                ("&Options...", ID_OPTIONS),
            ],
        ),
        (
            "&Branch",
            &[
                ("&Create From Name Field", ID_CREATE_BRANCH),
                ("&Checkout...", ID_CHECKOUT_REVISION),
                ("Check&out Selected", ID_SWITCH_BRANCH),
                ("Re&name...", ID_RENAME_BRANCH),
                ("&Delete Selected...", ID_DELETE_BRANCH),
                ("Re&set...", ID_RESET_BRANCH),
            ],
        ),
        (
            "&Commit",
            &[
                ("&Amend Last Commit", ID_AMEND_CHECK),
                ("", 0),
                ("&Rescan\tCtrl+R", ID_REFRESH),
                ("", 0),
                ("&Stage To Commit", ID_STAGE),
                ("Stage &Changed Files To Commit", ID_STAGE_ALL),
                ("&Unstage From Commit", ID_UNSTAGE),
                ("Unstage A&ll", ID_UNSTAGE_ALL),
                ("Re&vert Changes", ID_DISCARD),
                ("", 0),
                ("Stage &Hunk", ID_STAGE_HUNK),
                ("Stage Li&nes", ID_STAGE_LINE),
                ("Revert Hun&k", ID_REVERT_HUNK),
                ("Revert L&ine", ID_REVERT_LINE),
                ("Und&o Revert", ID_UNDO_REVERT),
                ("", 0),
                ("Si&gn Off\tCtrl+S", ID_SIGN_OFF),
                ("Commi&t\tCtrl+Enter", ID_COMMIT),
            ],
        ),
        (
            "&Merge",
            &[
                ("&Local Merge...", ID_MERGE_BRANCH),
                ("&Abort Merge...", ID_ABORT_MERGE),
                ("", 0),
                ("Use &Ours", ID_USE_OURS),
                ("Use &Theirs", ID_USE_THEIRS),
                ("&Mark Resolved", ID_MARK_RESOLVED),
                ("Show &Base", ID_SHOW_BASE),
                ("Merge T&ool", ID_MERGE_TOOL),
            ],
        ),
        (
            "Re&mote",
            &[
                ("&Fetch", ID_FETCH),
                ("&Pull", ID_PULL),
                ("Pu&sh...", ID_PUSH_DIALOG),
                ("&Cancel Operation", ID_CANCEL_OPERATION),
                ("", 0),
                ("&Add...", ID_ADD_REMOTE),
                ("&Remove Remote...", ID_REMOVE_REMOTE),
                ("&Delete Branch...", ID_DELETE_REMOTE_BRANCH),
            ],
        ),
        (
            "&Tag",
            &[
                ("&Create...", ID_CREATE_TAG),
                ("&Delete Selected...", ID_DELETE_TAG),
                ("&Push Selected...", ID_PUSH_TAG),
                ("Delete Remote &Tag...", ID_DELETE_REMOTE_TAG),
            ],
        ),
        (
            "&Tools",
            &[
                ("&Run Selected Tool", ID_RUN_TOOL),
                ("", 0),
                ("&Add...", ID_ADD_TOOL),
                ("&Remove...", ID_REMOVE_TOOL),
            ],
        ),
        ("&Help", &[("&About Git GUI Rust", ID_ABOUT)]),
    ]
}

#[derive(Default)]
struct ToolMenuNode {
    children: BTreeMap<String, ToolMenuNode>,
    tool_index: Option<usize>,
}

fn tool_scope_name(scope: Option<&GuiToolConfigScope>) -> &'static str {
    match scope {
        Some(scope) if scope.local => "Repository",
        Some(scope) if scope.global => "Global",
        Some(_) => "System",
        None => "System",
    }
}

fn tool_menu_tree(
    tools: &[GuiTool],
    scopes: &[GuiToolConfigScope],
    base_branch: Option<&str>,
) -> BTreeMap<String, ToolMenuNode> {
    let mut roots = BTreeMap::new();
    for (index, tool) in tools.iter().enumerate() {
        let scope = scopes
            .iter()
            .find(|scope| scope.name.eq_ignore_ascii_case(&tool.name));
        let scope_name = tool_scope_name(scope);
        let display = tool.name.replace("@BASE@", base_branch.unwrap_or_default());
        let mut node = roots
            .entry(scope_name.to_owned())
            .or_insert_with(ToolMenuNode::default);
        let parts = display.split('/').collect::<Vec<_>>();
        for part in &parts {
            node = node
                .children
                .entry((*part).to_owned())
                .or_insert_with(ToolMenuNode::default);
        }
        node.tool_index = Some(index);
    }
    roots
}

unsafe fn append_tool_menu_node(menu: Handle, node: &ToolMenuNode) {
    const MF_POPUP: u32 = 0x0010;
    for (label, child) in &node.children {
        let label = wide(label);
        if child.tool_index.is_some() && child.children.is_empty() {
            let id = TOOL_MENU_COMMAND_BASE as usize + child.tool_index.unwrap();
            unsafe { AppendMenuW(menu, 0, id, label.as_ptr()) };
        } else {
            let popup = unsafe { CreatePopupMenu() };
            if popup.is_null() {
                continue;
            }
            unsafe { append_tool_menu_node(popup, child) };
            unsafe { AppendMenuW(menu, MF_POPUP, popup as usize, label.as_ptr()) };
            if let Some(index) = child.tool_index {
                unsafe { AppendMenuW(popup, 0x0800, 0, null()) };
                let run_label = wide("Run");
                unsafe {
                    AppendMenuW(
                        popup,
                        0,
                        TOOL_MENU_COMMAND_BASE as usize + index,
                        run_label.as_ptr(),
                    )
                };
            }
        }
    }
}

unsafe fn rebuild_tools_menu(app: &App, scopes: &[GuiToolConfigScope], base: Option<&str>) {
    if app.tool_menu.is_null() {
        return;
    }
    const MF_BYPOSITION: u32 = 0x0400;
    while unsafe { GetMenuItemCount(app.tool_menu) } > 0 {
        unsafe { DeleteMenu(app.tool_menu, 0, MF_BYPOSITION) };
    }
    let tree = tool_menu_tree(&app.gui_tools, scopes, base);
    unsafe {
        append_tool_menu_node(
            app.tool_menu,
            &ToolMenuNode {
                children: tree,
                tool_index: None,
            },
        )
    };
    const MF_SEPARATOR: u32 = 0x0800;
    unsafe { AppendMenuW(app.tool_menu, MF_SEPARATOR, 0, null()) };
    for (label, id) in [
        ("Run Selected Tool", ID_RUN_TOOL),
        ("Add...", ID_ADD_TOOL),
        ("Remove...", ID_REMOVE_TOOL),
    ] {
        let label = wide(label);
        unsafe { AppendMenuW(app.tool_menu, 0, usize::from(id), label.as_ptr()) };
    }
}

unsafe fn create_main_menu(window: Handle) -> Handle {
    const MF_POPUP: u32 = 0x0010;
    const MF_SEPARATOR: u32 = 0x0800;
    let bar = unsafe { CreateMenu() };
    if bar.is_null() {
        return null_mut();
    }
    let mut tools_popup = null_mut();
    for (title, items) in main_menu_items() {
        let popup = unsafe { CreatePopupMenu() };
        if popup.is_null() {
            continue;
        }
        for &(label, id) in items {
            if id == 0 {
                unsafe { AppendMenuW(popup, MF_SEPARATOR, 0, null()) };
            } else {
                let label = wide(label);
                unsafe { AppendMenuW(popup, 0, usize::from(id), label.as_ptr()) };
            }
        }
        let title = wide(title);
        unsafe { AppendMenuW(bar, MF_POPUP, popup as usize, title.as_ptr()) };
        if String::from_utf16_lossy(&title)
            .trim_end_matches('\0')
            .replace('&', "")
            == "Tools"
        {
            tools_popup = popup;
        }
    }
    unsafe { SetMenu(window, bar) };
    tools_popup
}

unsafe fn show_context_menu(window: Handle, app: &mut App, kind: ContextMenuKind, x: i32, y: i32) {
    const MF_SEPARATOR: u32 = 0x0800;
    const TPM_RETURNCMD: u32 = 0x0100;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }
    let append = |label: &str, id: u16| {
        let label = wide(label);
        unsafe { AppendMenuW(menu, 0, usize::from(id), label.as_ptr()) };
    };
    let separator = || unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, null()) };
    match kind {
        ContextMenuKind::File if app.selected_file.as_ref().is_some_and(|file| file.staged) => {
            append("Unstage File", ID_UNSTAGE);
        }
        ContextMenuKind::File => {
            append("Stage File", ID_STAGE);
            append("Revert File...", ID_DISCARD);
        }
        ContextMenuKind::Diff => {
            append("Stage/Unstage Hunk", ID_STAGE_HUNK);
            append("Stage/Unstage Lines", ID_STAGE_LINE);
            separator();
            append("Revert Hunk", ID_REVERT_HUNK);
            append("Revert Lines", ID_REVERT_LINE);
            append("Undo Revert", ID_UNDO_REVERT);
        }
    }
    separator();
    append("Copy Path", ID_COPY_PATH);
    append("Copy Unix Path", ID_COPY_UNIX_PATH);
    separator();
    append("Blame Selected File", ID_BLAME);
    append("Browse Branch Files...", ID_BROWSE_FILES);
    append("Run Selected Tool", ID_RUN_TOOL);
    unsafe { sync_menu_popup(app, menu) };
    let selected = unsafe {
        TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            x,
            y,
            0,
            window,
            null(),
        )
    };
    unsafe { DestroyMenu(menu) };
    if let Ok(id) = u16::try_from(selected)
        && id != 0
    {
        match id {
            ID_COPY_PATH | ID_COPY_UNIX_PATH => unsafe {
                copy_selected_file_path(app, id == ID_COPY_UNIX_PATH)
            },
            _ => unsafe { handle_command(app, id as usize) },
        }
    }
}

/// Mirrors each opening menu's item state from the control that implements it.
unsafe fn sync_menu_popup(app: &App, menu: Handle) {
    const MF_GRAYED: u32 = 0x0001;
    const MF_CHECKED: u32 = 0x0008;
    for position in 0..unsafe { GetMenuItemCount(menu) } {
        let id = unsafe { GetMenuItemID(menu, position) };
        let Ok(id) = u16::try_from(id) else {
            continue;
        };
        if id == 0 {
            continue;
        }
        if id >= TOOL_MENU_COMMAND_BASE {
            let index = usize::from(id - TOOL_MENU_COMMAND_BASE);
            let enabled = app.worker.is_none()
                && app
                    .gui_tools
                    .get(index)
                    .is_some_and(|tool| !tool.needs_file || app.selected_file.is_some());
            unsafe { EnableMenuItem(menu, u32::from(id), if enabled { 0 } else { MF_GRAYED }) };
            continue;
        }
        let control = unsafe { control_by_id(app, id) };
        if control.is_null() {
            if matches!(
                id,
                ID_RENAME_BRANCH
                    | ID_RESET_BRANCH
                    | ID_DATABASE_STATS
                    | ID_DATABASE_COMPRESS
                    | ID_DATABASE_VERIFY
            ) {
                let enabled = app.worker.is_none()
                    && unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } != BST_CHECKED;
                unsafe { EnableMenuItem(menu, u32::from(id), if enabled { 0 } else { MF_GRAYED }) };
            }
            continue;
        }
        let enabled = unsafe { IsWindowEnabled(control) } != 0;
        unsafe { EnableMenuItem(menu, u32::from(id), if enabled { 0 } else { MF_GRAYED }) };
        if id == ID_AMEND_CHECK {
            let checked = unsafe { SendMessageW(control, BM_GETCHECK, 0, 0) } == BST_CHECKED;
            unsafe { CheckMenuItem(menu, u32::from(id), if checked { MF_CHECKED } else { 0 }) };
        }
        if matches!(id, ID_STAGE_HUNK | ID_STAGE_LINE) {
            // These buttons switch between Stage and Unstage with the selected list.
            let label = wide(&get_text(control));
            unsafe { ModifyMenuW(menu, u32::from(id), 0, usize::from(id), label.as_ptr()) };
            unsafe { EnableMenuItem(menu, u32::from(id), if enabled { 0 } else { MF_GRAYED }) };
        }
    }
}

/// Runs Edit menu commands against the focused text control, as Tcl's Edit menu does.
unsafe fn edit_focused_control(id: u16) {
    const EM_SETSEL: u32 = 0x00b1;
    const EM_UNDO: u32 = 0x00c7;
    const WM_CUT: u32 = 0x0300;
    const WM_COPY: u32 = 0x0301;
    const WM_PASTE: u32 = 0x0302;
    const WM_CLEAR: u32 = 0x0303;
    let focus = unsafe { GetFocus() };
    if focus.is_null() {
        return;
    }
    let (message, wparam, lparam) = match id {
        ID_EDIT_UNDO => (EM_UNDO, 0, 0),
        ID_EDIT_CUT => (WM_CUT, 0, 0),
        ID_EDIT_COPY => (WM_COPY, 0, 0),
        ID_EDIT_PASTE => (WM_PASTE, 0, 0),
        ID_EDIT_DELETE => (WM_CLEAR, 0, 0),
        ID_EDIT_SELECT_ALL => (EM_SETSEL, 0, -1),
        _ => return,
    };
    unsafe { SendMessageW(focus, message, wparam, lparam) };
}

/// Shows merge-only buttons while a merge or conflict is active; requests a relayout on change.
unsafe fn update_conflict_controls(app: &App) {
    let active = app.merge_in_progress || app.statuses.iter().any(FileStatus::is_unmerged);
    let mut changed = false;
    for id in CONFLICT_CONTROLS {
        let control = unsafe { control_by_id(app, id) };
        if !control.is_null()
            && (unsafe { GetWindowLongPtrW(control, -16) } as u32 & WS_VISIBLE != 0) != active
        {
            unsafe { ShowWindow(control, if active { SW_SHOW } else { 0 }) };
            changed = true;
        }
    }
    if changed {
        let window = unsafe { GetParent(app.staged_list) };
        unsafe { PostMessageW(window, WM_APP_RELAYOUT, 0, 0) };
    }
}

/// Applies `gui.fontui` to the main window and `gui.fontdiff` to the diff and commit editors.
unsafe fn apply_app_fonts(app: &mut App) -> Option<String> {
    let (fonts, error) = match app.repository.gui_fonts() {
        Ok(fonts) => (fonts, None),
        Err(error) => (
            (GuiFont::ui_default(), GuiFont::diff_default()),
            Some(error.to_string()),
        ),
    };
    let window = unsafe { GetParent(app.staged_list) };
    let handles = unsafe { GuiFontHandles::new(window, &fonts.0, &fonts.1) };
    handles.apply_to_window(window, &[app.diff_view, app.commit_message]);
    CURRENT_UI_FONT.set(handles.ui as usize);
    // Replacing the old handles frees them only after every control uses the new fonts.
    app.fonts = Some(handles);
    unsafe { relayout(app) };
    if let Some(error) = &error {
        set_text(app.status_text, error);
    }
    error
}

fn tool_list(app: &App) -> Handle {
    unsafe { control_by_id(app, ID_TOOL_LIST) }
}

unsafe fn handle_command(app: &mut App, wparam: usize) {
    let id = (wparam & 0xffff) as u16;
    let notification = ((wparam >> 16) & 0xffff) as u16;

    match (id, notification) {
        (ID_REFRESH, BN_CLICKED) => unsafe { refresh(app) },
        (ID_STAGE, BN_CLICKED) => unsafe { change_index(app, true) },
        (ID_UNSTAGE, BN_CLICKED) => unsafe { change_index(app, false) },
        (ID_STAGE_ALL, BN_CLICKED) => unsafe { stage_all(app) },
        (ID_UNSTAGE_ALL, BN_CLICKED) => unsafe { unstage_all(app) },
        (ID_COMMIT, BN_CLICKED) => unsafe { commit_changes(app) },
        (ID_AMEND_CHECK, BN_CLICKED) => unsafe { toggle_amend(app) },
        (ID_STAGED_LIST, LBN_SELCHANGE) => unsafe { select_file(app, true) },
        (ID_UNSTAGED_LIST, LBN_SELCHANGE) => unsafe { select_file(app, false) },
        (ID_STAGED_LIST, LBN_DBLCLK) => unsafe {
            select_file(app, true);
            change_index(app, false);
        },
        (ID_UNSTAGED_LIST, LBN_DBLCLK) => unsafe {
            select_file(app, false);
            change_index(app, true);
        },
        (ID_HISTORY_LIST, LBN_SELCHANGE) => unsafe { select_commit(app) },
        (ID_BRANCH_LIST, CBN_SELCHANGE) => unsafe { update_actions(app) },
        (ID_BRANCH_NAME, EN_CHANGE) => unsafe { update_actions(app) },
        (ID_SWITCH_BRANCH, BN_CLICKED) => unsafe { switch_branch(app) },
        (ID_MERGE_BRANCH, BN_CLICKED) => unsafe { merge_branch(app) },
        (ID_CREATE_BRANCH, BN_CLICKED) => unsafe { create_branch(app) },
        (ID_DELETE_BRANCH, BN_CLICKED) => unsafe { delete_branch(app) },
        (ID_ABORT_MERGE, BN_CLICKED) => unsafe { abort_merge(app) },
        (ID_DISCARD, BN_CLICKED) => unsafe { discard_changes(app) },
        (ID_SIGN_OFF, BN_CLICKED) => unsafe { sign_off(app) },
        (ID_REMOTE_LIST, CBN_SELCHANGE) => unsafe { update_actions(app) },
        (ID_FETCH, BN_CLICKED) => unsafe { begin_network_operation(app, NetworkOperation::Fetch) },
        (ID_PULL, BN_CLICKED) => unsafe { begin_network_operation(app, NetworkOperation::Pull) },
        (ID_PUSH_DIALOG, BN_CLICKED) => unsafe { show_push_dialog(app) },
        (ID_CANCEL_OPERATION, BN_CLICKED) => {
            if let Some(token) = &app.worker_token {
                token.cancel();
                set_text(app.status_text, "Cancelling Git operation...");
            }
        }
        (ID_EXPLORE, BN_CLICKED) => match app.repository.explore_working_copy() {
            Ok(()) => set_text(app.status_text, "Opened the working copy in Explorer."),
            Err(error) => set_text(app.status_text, &error.to_string()),
        },
        (ID_GIT_BASH, BN_CLICKED) => match app.repository.open_git_bash() {
            Ok(()) => set_text(app.status_text, "Opened Git Bash."),
            Err(error) => set_text(app.status_text, &error.to_string()),
        },
        (ID_VISUALIZE_CURRENT, BN_CLICKED) => {
            match app.repository.visualize_history(Some(&app.current_head)) {
                Ok(()) => set_text(app.status_text, "Opened current-branch history."),
                Err(error) => set_text(app.status_text, &error.to_string()),
            }
        }
        (ID_VISUALIZE_ALL, BN_CLICKED) => match app.repository.visualize_history(None) {
            Ok(()) => set_text(app.status_text, "Opened all-branch history."),
            Err(error) => set_text(app.status_text, &error.to_string()),
        },
        (ID_STAGE_HUNK, BN_CLICKED) => unsafe { change_index_hunk(app) },
        (ID_STAGE_LINE, BN_CLICKED) => unsafe { change_index_line(app) },
        (ID_REVERT_HUNK, BN_CLICKED) => unsafe { revert_hunk(app) },
        (ID_REVERT_LINE, BN_CLICKED) => unsafe { revert_line(app) },
        (ID_UNDO_REVERT, BN_CLICKED) => unsafe { undo_revert(app) },
        (ID_TAG_LIST, CBN_SELCHANGE) => unsafe { update_actions(app) },
        (ID_TAG_NAME, EN_CHANGE) => unsafe { update_actions(app) },
        (ID_CREATE_TAG, BN_CLICKED) => unsafe { create_tag(app) },
        (ID_DELETE_TAG, BN_CLICKED) => unsafe { delete_tag(app) },
        (ID_PUSH_TAG, BN_CLICKED) => unsafe { begin_tag_operation(app, false) },
        (ID_DELETE_REMOTE_TAG, BN_CLICKED) => unsafe { begin_tag_operation(app, true) },
        (ID_TOOL_LIST, CBN_SELCHANGE) => unsafe { update_actions(app) },
        (ID_RUN_TOOL, BN_CLICKED) => unsafe { run_gui_tool(app) },
        (ID_ADD_TOOL, BN_CLICKED) => unsafe { add_gui_tool(app) },
        (ID_REMOVE_TOOL, BN_CLICKED) => unsafe { remove_gui_tool(app) },
        (ID_BLAME, BN_CLICKED) => unsafe { show_blame(app) },
        (ID_USE_OURS, BN_CLICKED) => unsafe { resolve_selected_conflict(app, ConflictSide::Ours) },
        (ID_USE_THEIRS, BN_CLICKED) => unsafe {
            resolve_selected_conflict(app, ConflictSide::Theirs)
        },
        (ID_MARK_RESOLVED, BN_CLICKED) => unsafe { mark_selected_resolved(app) },
        (ID_SHOW_BASE, BN_CLICKED) => unsafe { show_conflict_base(app) },
        (ID_MERGE_TOOL, BN_CLICKED) => unsafe { run_selected_merge_tool(app) },
        (ID_REMOVE_REMOTE, BN_CLICKED) => unsafe { remove_remote(app) },
        (ID_ADD_REMOTE, BN_CLICKED) => unsafe { add_remote(app) },
        (ID_DELETE_REMOTE_BRANCH, BN_CLICKED) => unsafe { delete_remote_branch(app) },
        (ID_OPTIONS, BN_CLICKED) => unsafe { show_options(app) },
        (ID_DIFF_NEXT, BN_CLICKED) => unsafe { navigate_diff_change(app, true) },
        (ID_DIFF_PREVIOUS, BN_CLICKED) => unsafe { navigate_diff_change(app, false) },
        (ID_BROWSE_FILES, BN_CLICKED) => unsafe { show_file_browser(app) },
        _ => {}
    }
}

fn selected_remote(app: &App) -> Option<String> {
    let selected = unsafe { SendMessageW(app.remote_list(), CB_GETCURSEL, 0, 0) };
    usize::try_from(selected)
        .ok()
        .and_then(|index| app.remotes.get(index))
        .cloned()
}

fn selected_tag(app: &App) -> Option<String> {
    let selected = unsafe { SendMessageW(app.tag_list(), CB_GETCURSEL, 0, 0) };
    usize::try_from(selected)
        .ok()
        .and_then(|index| app.tags.get(index))
        .cloned()
}

unsafe fn begin_network_operation(app: &mut App, operation: NetworkOperation) {
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A Git network operation is already running.",
        );
        return;
    }
    let remote = selected_remote(app);
    if operation != NetworkOperation::Pull && remote.is_none() {
        set_text(app.status_text, "Select a remote first.");
        return;
    }
    let force_with_lease = operation == NetworkOperation::Push
        && unsafe { SendMessageW(control_by_id(app, ID_FORCE_WITH_LEASE), BM_GETCHECK, 0, 0) }
            == BST_CHECKED;
    if force_with_lease {
        let remote = remote.as_deref().unwrap_or_default();
        let prompt = wide(&format!(
            "Push with --force-with-lease to '{remote}'? This may rewrite the remote branch when the lease still matches."
        ));
        let caption = wide("Confirm Force Push");
        let parent = unsafe { GetParent(app.staged_list) };
        let answer = unsafe {
            MessageBoxW(
                parent,
                prompt.as_ptr(),
                caption.as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            )
        };
        if answer != IDYES {
            return;
        }
    }
    let set_upstream = operation == NetworkOperation::Push
        && unsafe { SendMessageW(control_by_id(app, ID_SET_UPSTREAM), BM_GETCHECK, 0, 0) }
            == BST_CHECKED;
    let prune = operation == NetworkOperation::Fetch
        && unsafe { SendMessageW(control_by_id(app, ID_PRUNE), BM_GETCHECK, 0, 0) } == BST_CHECKED;
    let root = app.repository.root().to_path_buf();
    let token = CancellationToken::default();
    let worker_token = token.clone();
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.staged_list) } as usize;
    thread::spawn(move || {
        let result = (|| {
            let repository = Repository::open(root)?;
            match operation {
                NetworkOperation::Fetch => {
                    let remote = remote.ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidInput, "select a remote first")
                    })?;
                    repository.fetch_cancellable(&remote, prune, &token)?;
                    Ok(if prune {
                        format!("Fetched from '{remote}' and pruned stale tracking branches.")
                    } else {
                        format!("Fetched from '{remote}'.")
                    })
                }
                NetworkOperation::Pull => {
                    repository.pull_fast_forward_cancellable(&token)?;
                    Ok("Fast-forward pull completed.".to_owned())
                }
                NetworkOperation::Push => {
                    let remote = remote.ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidInput, "select a remote first")
                    })?;
                    let branch = repository.push_current_branch_with_options_cancellable(
                        &remote,
                        set_upstream,
                        force_with_lease,
                        &token,
                    )?;
                    Ok(format!("Pushed '{branch}' to '{remote}'."))
                }
            }
        })();
        let _ = sender.send(WorkerResult {
            result,
            refresh: true,
            preview: None,
            completion: None,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
    app.worker = Some(receiver);
    app.worker_token = Some(worker_token);
    app.worker_cancellable = true;
    set_text(
        app.status_text,
        &format!("Running {:?}...", operation).to_ascii_lowercase(),
    );
    unsafe { update_actions(app) };
}

unsafe fn show_push_dialog(app: &mut App) {
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A background operation is already running.",
        );
        return;
    }
    let parent = unsafe { GetParent(app.staged_list) };
    let values = match unsafe {
        push_prompt(
            parent,
            app.branches.clone(),
            app.remotes.clone(),
            &app.current_head,
        )
    } {
        Ok(Some(values)) => values,
        Ok(None) => return,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    if values.force_with_lease {
        let prompt = wide(&format!(
            "Push {} branch(es) with --force-with-lease to '{}'? Fetch first so unseen remote commits are protected.",
            values.branches.len(),
            values.destination
        ));
        let caption = wide("Confirm Force-with-Lease Push");
        let answer = unsafe {
            MessageBoxW(
                parent,
                prompt.as_ptr(),
                caption.as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            )
        };
        if answer != IDYES {
            return;
        }
    }
    let root = app.repository.root().to_path_buf();
    let token = CancellationToken::default();
    let worker_token = token.clone();
    let (sender, receiver) = mpsc::channel();
    let window = parent as usize;
    let destination = values.destination.clone();
    thread::spawn(move || {
        let result = (|| {
            Repository::open(root)?.push_branches_cancellable(
                &values.destination,
                &values.branches,
                values.thin,
                values.tags,
                values.force_with_lease,
                &token,
            )?;
            Ok(format!(
                "Pushed {} branch(es) to '{destination}'.",
                values.branches.len()
            ))
        })();
        let _ = sender.send(WorkerResult {
            result,
            refresh: true,
            preview: None,
            completion: None,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
    app.worker = Some(receiver);
    app.worker_token = Some(worker_token);
    app.worker_cancellable = true;
    set_text(app.status_text, "Pushing selected branches...");
    unsafe { update_actions(app) };
}

unsafe fn push_prompt(
    parent: Handle,
    branches: Vec<String>,
    remotes: Vec<String>,
    current_head: &str,
) -> io::Result<Option<PushValues>> {
    let prompt = Box::new(RefCell::new(PushPrompt {
        branch_list: null_mut(),
        remote: null_mut(),
        url: null_mut(),
        thin: null_mut(),
        tags: null_mut(),
        force: null_mut(),
        branches,
        remotes,
        done: false,
        values: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustPushPrompt");
    let title = wide("Push Branches");
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            260,
            120,
            760,
            560,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<PushPrompt>).cast_mut().cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        let _source = unsafe {
            create_control(
                window,
                "STATIC",
                "Source branches (Ctrl/Shift selects multiple)",
                WS_CHILD | WS_VISIBLE,
                16,
                12,
                700,
                24,
                instance,
                0,
            )
        };
        state.branch_list = unsafe {
            create_control(
                window,
                "LISTBOX",
                "",
                WS_CHILD
                    | WS_VISIBLE
                    | WS_BORDER
                    | WS_VSCROLL
                    | WS_TABSTOP
                    | LBS_NOTIFY
                    | LBS_EXTENDEDSEL
                    | LBS_NOINTEGRALHEIGHT,
                16,
                40,
                708,
                244,
                instance,
                PUSH_BRANCH_LIST,
            )
        };
        const LB_SETSEL: u32 = 0x0185;
        for (index, branch) in state.branches.iter().enumerate() {
            let label = wide(branch);
            unsafe {
                SendMessageW(state.branch_list, LB_ADDSTRING, 0, label.as_ptr() as isize);
                if branch == current_head {
                    SendMessageW(state.branch_list, LB_SETSEL, 1, index as isize);
                }
            }
        }
        let _remote_label = unsafe {
            create_control(
                window,
                "STATIC",
                "Remote",
                WS_CHILD | WS_VISIBLE,
                16,
                300,
                84,
                24,
                instance,
                0,
            )
        };
        state.remote = unsafe {
            create_control(
                window,
                "COMBOBOX",
                "",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST,
                108,
                300,
                240,
                220,
                instance,
                PUSH_REMOTE,
            )
        };
        for remote in &state.remotes {
            let label = wide(remote);
            unsafe {
                SendMessageW(state.remote, CB_ADDSTRING, 0, label.as_ptr() as isize);
            }
        }
        if !state.remotes.is_empty() {
            unsafe { SendMessageW(state.remote, CB_SETCURSEL, 0, 0) };
        }
        let _url_label = unsafe {
            create_control(
                window,
                "STATIC",
                "Or arbitrary location",
                WS_CHILD | WS_VISIBLE,
                366,
                300,
                140,
                24,
                instance,
                0,
            )
        };
        state.url = unsafe {
            create_control(
                window,
                "EDIT",
                "",
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                512,
                300,
                212,
                28,
                instance,
                PUSH_URL,
            )
        };
        state.force = unsafe {
            create_control(
                window,
                "BUTTON",
                "Force with lease (fetch first; may rewrite remote branch)",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                16,
                348,
                708,
                28,
                instance,
                PUSH_FORCE,
            )
        };
        state.thin = unsafe {
            create_control(
                window,
                "BUTTON",
                "Use thin pack",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                16,
                382,
                220,
                28,
                instance,
                PUSH_THIN,
            )
        };
        state.tags = unsafe {
            create_control(
                window,
                "BUTTON",
                "Include tags",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                16,
                416,
                220,
                28,
                instance,
                PUSH_TAGS,
            )
        };
        let _ok = unsafe {
            create_control(
                window,
                "BUTTON",
                "Push",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                508,
                466,
                100,
                30,
                instance,
                PUSH_OK,
            )
        };
        let _cancel = unsafe {
            create_control(
                window,
                "BUTTON",
                "Cancel",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                620,
                466,
                100,
                30,
                instance,
                PUSH_CANCEL,
            )
        };
    }
    unsafe { show_modal(parent, window) };
    unsafe { UpdateWindow(window) };
    let mut message = std::mem::MaybeUninit::<Message>::uninit();
    loop {
        if prompt.borrow().done {
            break;
        }
        let result = unsafe { GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            unsafe { EnableWindow(parent, 1) };
            return Err(io::Error::last_os_error());
        }
        let message = unsafe { message.assume_init_ref() };
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().values.take())
}

unsafe fn begin_tag_operation(app: &mut App, delete: bool) {
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A Git network operation is already running.",
        );
        return;
    }
    let Some(remote) = selected_remote(app) else {
        set_text(app.status_text, "Select a remote first.");
        return;
    };
    let tag = selected_tag(app).or_else(|| {
        (!delete)
            .then(|| get_text(unsafe { control_by_id(app, ID_TAG_NAME) }))
            .filter(|name| !name.trim().is_empty())
    });
    let Some(tag) = tag else {
        set_text(app.status_text, "Select a tag first.");
        return;
    };
    if delete {
        let prompt = wide(&format!("Delete remote tag '{tag}' from '{remote}'?"));
        let caption = wide("Confirm Remote Tag Deletion");
        let parent = unsafe { GetParent(app.staged_list) };
        let answer = unsafe {
            MessageBoxW(
                parent,
                prompt.as_ptr(),
                caption.as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            )
        };
        if answer != IDYES {
            return;
        }
    }
    let root = app.repository.root().to_path_buf();
    let token = CancellationToken::default();
    let worker_token = token.clone();
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.staged_list) } as usize;
    thread::spawn(move || {
        let result = (|| {
            let repository = Repository::open(root)?;
            if delete {
                repository.delete_remote_tag(&remote, &tag, &token)?;
                Ok(format!("Deleted remote tag '{tag}' from '{remote}'."))
            } else {
                repository.push_tag(&remote, &tag, &token)?;
                Ok(format!("Pushed tag '{tag}' to '{remote}'."))
            }
        })();
        let _ = sender.send(WorkerResult {
            result,
            refresh: true,
            preview: None,
            completion: None,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
    app.worker = Some(receiver);
    app.worker_token = Some(worker_token);
    app.worker_cancellable = true;
    set_text(
        app.status_text,
        if delete {
            "Deleting remote tag..."
        } else {
            "Pushing tag..."
        },
    );
    unsafe { update_actions(app) };
}

unsafe fn create_tag(app: &mut App) {
    let name = get_text(unsafe { control_by_id(app, ID_TAG_NAME) });
    let name = if name.trim().is_empty() {
        let parent = unsafe { GetParent(app.staged_list) };
        match unsafe { named_value_prompt(parent, Vec::new(), "Create Tag", "Tag name", "Create") }
        {
            Ok(Some((_, name))) => name.trim().to_owned(),
            Ok(None) => return,
            Err(error) => {
                set_text(app.status_text, &error.to_string());
                return;
            }
        }
    } else {
        name.trim().to_owned()
    };
    if name.is_empty() {
        set_text(app.status_text, "Enter a tag name.");
        return;
    }
    let parent = unsafe { GetParent(app.staged_list) };
    let values = match unsafe { tag_prompt(parent, &name) } {
        Ok(Some(values)) => values,
        Ok(None) => return,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A background operation is already running.",
        );
        return;
    }
    let root = app.repository.root().to_path_buf();
    let (sender, receiver) = mpsc::channel();
    let window = parent as usize;
    let tag_name = name.clone();
    let signed = values.signed;
    let annotated = !values.message.is_empty();
    thread::spawn(move || {
        let result = (|| {
            let repository = Repository::open(root)?;
            if signed {
                repository.create_signed_tag(&name, &values.target, &values.message)?;
            } else {
                repository.create_tag(
                    &name,
                    &values.target,
                    (!values.message.is_empty()).then_some(values.message.as_str()),
                )?;
            }
            Ok(format!(
                "Created {} tag '{name}' at '{}'.",
                if signed {
                    "signed"
                } else if annotated {
                    "annotated"
                } else {
                    "lightweight"
                },
                values.target
            ))
        })();
        let _ = sender.send(WorkerResult {
            result,
            refresh: true,
            preview: None,
            completion: None,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
    app.worker = Some(receiver);
    app.worker_token = None;
    app.worker_cancellable = false;
    set_text(app.status_text, &format!("Creating tag '{tag_name}'..."));
    unsafe { update_actions(app) };
}

unsafe fn tag_prompt(parent: Handle, name: &str) -> io::Result<Option<TagPromptValues>> {
    let prompt = Box::new(RefCell::new(TagPrompt {
        target: null_mut(),
        message: null_mut(),
        signed: null_mut(),
        done: false,
        values: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustTagPrompt");
    let title = wide(&format!("Create Tag '{name}'"));
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            250,
            160,
            640,
            360,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<TagPrompt>).cast_mut().cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        let _target_label = unsafe {
            create_control(
                window,
                "STATIC",
                "Target",
                WS_CHILD | WS_VISIBLE,
                16,
                16,
                80,
                24,
                instance,
                0,
            )
        };
        state.target = unsafe {
            create_control(
                window,
                "EDIT",
                "HEAD",
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                100,
                16,
                516,
                28,
                instance,
                TAG_PROMPT_TARGET,
            )
        };
        let _message_label = unsafe {
            create_control(
                window,
                "STATIC",
                "Annotation message (leave blank for a lightweight tag)",
                WS_CHILD | WS_VISIBLE,
                16,
                56,
                600,
                24,
                instance,
                0,
            )
        };
        state.message = unsafe {
            create_control(
                window,
                "EDIT",
                "",
                WS_CHILD
                    | WS_VISIBLE
                    | WS_BORDER
                    | WS_TABSTOP
                    | WS_VSCROLL
                    | ES_MULTILINE
                    | ES_AUTOVSCROLL
                    | ES_WANTRETURN,
                16,
                84,
                600,
                152,
                instance,
                TAG_PROMPT_MESSAGE,
            )
        };
        state.signed = unsafe {
            create_control(
                window,
                "BUTTON",
                "Sign annotated tag with Git's configured signing key",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                16,
                246,
                420,
                28,
                instance,
                TAG_PROMPT_SIGNED,
            )
        };
        let _ok = unsafe {
            create_control(
                window,
                "BUTTON",
                "Create",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                424,
                282,
                92,
                30,
                instance,
                TAG_PROMPT_OK,
            )
        };
        let _cancel = unsafe {
            create_control(
                window,
                "BUTTON",
                "Cancel",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                524,
                282,
                92,
                30,
                instance,
                TAG_PROMPT_CANCEL,
            )
        };
    }
    unsafe { show_modal(parent, window) };
    unsafe { UpdateWindow(window) };
    let mut message = std::mem::MaybeUninit::<Message>::uninit();
    loop {
        if prompt.borrow().done {
            break;
        }
        let result = unsafe { GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            unsafe { EnableWindow(parent, 1) };
            return Err(io::Error::last_os_error());
        }
        let message = unsafe { message.assume_init_ref() };
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().values.take())
}

fn validate_tag_prompt_values(target: &str, message: &str, signed: bool) -> io::Result<()> {
    if target.trim().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "tag target cannot be empty",
        ));
    }
    if signed && message.trim().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "signed tags require an annotation",
        ));
    }
    Ok(())
}

unsafe fn delete_tag(app: &mut App) {
    let Some(tag) = selected_tag(app) else {
        set_text(app.status_text, "Select a local tag first.");
        return;
    };
    let prompt = wide(&format!("Delete local tag '{tag}'?"));
    let caption = wide("Confirm Tag Deletion");
    let parent = unsafe { GetParent(app.staged_list) };
    let answer = unsafe {
        MessageBoxW(
            parent,
            prompt.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if answer != IDYES {
        return;
    }
    unsafe { start_local_mutation(app, LocalMutation::DeleteTag(tag)) };
}

unsafe fn remove_remote(app: &mut App) {
    let Some(remote) = selected_remote(app) else {
        set_text(app.status_text, "Select a remote first.");
        return;
    };
    let prompt = wide(&format!(
        "Remove remote '{remote}' from this repository configuration?"
    ));
    let caption = wide("Confirm Remote Removal");
    let parent = unsafe { GetParent(app.staged_list) };
    let answer = unsafe {
        MessageBoxW(
            parent,
            prompt.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if answer != IDYES {
        return;
    }
    unsafe { start_local_mutation(app, LocalMutation::RemoveRemote(remote)) };
}

unsafe fn delete_remote_branch(app: &mut App) {
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A background operation is already running.",
        );
        return;
    }
    let Some(remote) = selected_remote(app) else {
        set_text(app.status_text, "Select a remote first.");
        return;
    };
    let prefix = format!("refs/remotes/{remote}/");
    let branches = match app.repository.remote_tracking_branches() {
        Ok(branches) => branches
            .into_iter()
            .filter(|branch| branch.starts_with(&prefix))
            .collect::<Vec<_>>(),
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    if branches.is_empty() {
        set_text(
            app.status_text,
            &format!("No cached remote branches exist for '{remote}'. Fetch first."),
        );
        return;
    }
    let parent = unsafe { GetParent(app.staged_list) };
    let values = match unsafe {
        remote_delete_prompt(
            parent,
            &remote,
            branches,
            app.branches.clone(),
            &app.current_head,
        )
    } {
        Ok(Some(values)) => values,
        Ok(None) => return,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let branch_labels = values
        .branches
        .iter()
        .map(|branch| branch.strip_prefix(&prefix).unwrap_or(branch))
        .collect::<Vec<_>>()
        .join(", ");
    let policy = values
        .merged_into
        .as_deref()
        .map(|branch| format!(" only after verifying that each is merged into '{branch}'"))
        .unwrap_or_else(|| " without a merged-into safety check".to_owned());
    let prompt = wide(&format!(
        "Delete {branch_labels} from remote '{remote}'{policy}?"
    ));
    let caption = wide("Confirm Remote Branch Deletion");
    let answer = unsafe {
        MessageBoxW(
            parent,
            prompt.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if answer != IDYES {
        return;
    }
    let root = app.repository.root().to_path_buf();
    let token = CancellationToken::default();
    let worker_token = token.clone();
    let (sender, receiver) = mpsc::channel();
    let window = parent as usize;
    let result_remote = remote.clone();
    thread::spawn(move || {
        let result = (|| {
            Repository::open(root)?.delete_remote_branches_with_policy(
                &remote,
                &values.branches,
                values.merged_into.as_deref(),
                &token,
            )?;
            Ok(format!(
                "Deleted {} remote branch{} from '{result_remote}'.",
                values.branches.len(),
                if values.branches.len() == 1 { "" } else { "es" }
            ))
        })();
        let _ = sender.send(WorkerResult {
            result,
            refresh: true,
            preview: None,
            completion: None,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
    app.worker = Some(receiver);
    app.worker_token = Some(worker_token);
    app.worker_cancellable = true;
    set_text(app.status_text, "Deleting remote branches...");
    unsafe { update_actions(app) };
}

unsafe fn remote_delete_prompt(
    parent: Handle,
    remote: &str,
    branches: Vec<String>,
    local_branches: Vec<String>,
    current_head: &str,
) -> io::Result<Option<RemoteDeleteValues>> {
    let prompt = Box::new(RefCell::new(RemoteDeletePrompt {
        branch_list: null_mut(),
        local_branch: null_mut(),
        safe: null_mut(),
        branches,
        local_branches,
        done: false,
        values: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustRemoteDeletePrompt");
    let title = wide(&format!("Delete Branches from '{remote}'"));
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            320,
            160,
            720,
            520,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<RemoteDeletePrompt>)
                .cast_mut()
                .cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        let _label = unsafe {
            create_control(
                window,
                "STATIC",
                "Remote branches (Ctrl/Shift selects multiple)",
                WS_CHILD | WS_VISIBLE,
                16,
                12,
                680,
                24,
                instance,
                0,
            )
        };
        state.branch_list = unsafe {
            create_control(
                window,
                "LISTBOX",
                "",
                WS_CHILD
                    | WS_VISIBLE
                    | WS_BORDER
                    | WS_VSCROLL
                    | WS_TABSTOP
                    | LBS_NOTIFY
                    | LBS_EXTENDEDSEL
                    | LBS_NOINTEGRALHEIGHT,
                16,
                40,
                680,
                300,
                instance,
                REMOTE_DELETE_LIST,
            )
        };
        let prefix = format!("refs/remotes/{remote}/");
        for branch in &state.branches {
            let label = wide(branch.strip_prefix(&prefix).unwrap_or(branch));
            unsafe {
                SendMessageW(state.branch_list, LB_ADDSTRING, 0, label.as_ptr() as isize);
            }
        }
        state.safe = unsafe {
            create_control(
                window,
                "BUTTON",
                "Delete only if merged into",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                16,
                352,
                220,
                28,
                instance,
                REMOTE_DELETE_SAFE,
            )
        };
        unsafe { SendMessageW(state.safe, BM_SETCHECK, 1, 0) };
        state.local_branch = unsafe {
            create_control(
                window,
                "COMBOBOX",
                "",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST,
                244,
                352,
                340,
                220,
                instance,
                REMOTE_DELETE_BRANCH,
            )
        };
        let mut selected_index = None;
        for (index, branch) in state.local_branches.iter().enumerate() {
            let label = wide(branch);
            unsafe {
                SendMessageW(state.local_branch, CB_ADDSTRING, 0, label.as_ptr() as isize);
            }
            if branch == current_head {
                selected_index = Some(index);
            }
        }
        if let Some(index) = selected_index {
            unsafe { SendMessageW(state.local_branch, CB_SETCURSEL, index, 0) };
        }
        let _delete = unsafe {
            create_control(
                window,
                "BUTTON",
                "Continue...",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                480,
                414,
                100,
                30,
                instance,
                REMOTE_DELETE_OK,
            )
        };
        let _cancel = unsafe {
            create_control(
                window,
                "BUTTON",
                "Cancel",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                592,
                414,
                100,
                30,
                instance,
                REMOTE_DELETE_CANCEL,
            )
        };
    }
    unsafe { show_modal(parent, window) };
    unsafe { UpdateWindow(window) };
    let mut message = std::mem::MaybeUninit::<Message>::uninit();
    loop {
        if prompt.borrow().done {
            break;
        }
        let result = unsafe { GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            unsafe { EnableWindow(parent, 1) };
            return Err(io::Error::last_os_error());
        }
        let message = unsafe { message.assume_init_ref() };
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().values.take())
}

unsafe fn add_remote(app: &mut App) {
    let parent = unsafe { GetParent(app.staged_list) };
    match unsafe { remote_prompt(parent) } {
        Ok(Some((name, url))) => unsafe {
            start_local_mutation(app, LocalMutation::AddRemote { name, url })
        },
        Ok(None) => {}
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn show_options(app: &mut App) {
    let options = match app.repository.gui_behavior_options() {
        Ok(options) => options,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let parent = unsafe { GetParent(app.staged_list) };
    let global_options = app.repository.global_gui_behavior_options().ok();
    let fonts = app
        .repository
        .gui_fonts()
        .unwrap_or_else(|_| (GuiFont::ui_default(), GuiFont::diff_default()));
    let result = match unsafe { options_prompt(parent, options, global_options, fonts.clone()) } {
        Ok(Some(result)) => result,
        Ok(None) => return,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let OptionsResult {
        options: updated,
        global,
        fonts: updated_fonts,
    } = result;
    unsafe {
        start_local_mutation(
            app,
            LocalMutation::SaveOptions {
                options: updated,
                global,
                fonts: (updated_fonts != fonts).then_some(updated_fonts),
            },
        )
    };
}

unsafe fn show_file_browser(app: &mut App) {
    let parent = unsafe { GetParent(app.staged_list) };
    if let Err(error) = unsafe { file_browser(parent, &app.repository.root()) } {
        set_text(app.status_text, &error.to_string());
    }
}

unsafe fn file_browser(parent: Handle, root: &std::path::Path) -> io::Result<()> {
    let repository = Repository::open(root)?;
    let prompt = Box::new(RefCell::new(BrowserPrompt {
        repository,
        revision: null_mut(),
        filter: null_mut(),
        file_list: null_mut(),
        preview: null_mut(),
        committed: true,
        files: Vec::new(),
        visible_files: Vec::new(),
        blame: Vec::new(),
        worker: None,
        worker_generation: 0,
        done: false,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustFileBrowser");
    let title = wide("Browse Files");
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            180,
            100,
            1320,
            720,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<BrowserPrompt>)
                .cast_mut()
                .cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    let browser_fonts;
    {
        let mut state = prompt.borrow_mut();
        let _revision_label = unsafe {
            create_control(
                window,
                "STATIC",
                "Committed revision",
                WS_CHILD | WS_VISIBLE,
                12,
                12,
                130,
                24,
                instance,
                0,
            )
        };
        state.revision = unsafe {
            create_control(
                window,
                "EDIT",
                "HEAD",
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                148,
                12,
                240,
                28,
                instance,
                BROWSER_REVISION,
            )
        };
        for (id, label, x, width) in [
            (BROWSER_LOAD_COMMITTED, "Load Commit", 396, 100),
            (BROWSER_LOAD_WORKTREE, "Working Tree", 504, 112),
            (BROWSER_SHOW_CONTENTS, "Show Contents", 624, 108),
            (BROWSER_BLAME, "Blame", 740, 68),
            (BROWSER_BLAME_PARENT, "Parent Blame", 816, 104),
            (BROWSER_BLAME_HISTORY, "History", 928, 60),
            (BROWSER_COMMIT_DETAIL, "Commit Detail", 996, 92),
            (BROWSER_OPEN_SUBMODULE, "Open Submodule", 1096, 112),
            (BROWSER_CLOSE, "Close", 1216, 88),
        ] {
            let _ = unsafe {
                create_control(
                    window,
                    "BUTTON",
                    label,
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                    x,
                    12,
                    width,
                    28,
                    instance,
                    id,
                )
            };
        }
        let _filter_label = unsafe {
            create_control(
                window,
                "STATIC",
                "Filter paths",
                WS_CHILD | WS_VISIBLE,
                12,
                48,
                80,
                24,
                instance,
                0,
            )
        };
        state.filter = unsafe {
            create_control(
                window,
                "EDIT",
                "",
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                96,
                48,
                520,
                28,
                instance,
                BROWSER_FILTER,
            )
        };
        state.file_list = unsafe {
            create_control(
                window,
                "LISTBOX",
                "",
                WS_CHILD
                    | WS_VISIBLE
                    | WS_BORDER
                    | WS_VSCROLL
                    | WS_TABSTOP
                    | LBS_NOTIFY
                    | LBS_NOINTEGRALHEIGHT,
                12,
                86,
                320,
                574,
                instance,
                BROWSER_FILE_LIST,
            )
        };
        state.preview = unsafe {
            create_control(
                window,
                "EDIT",
                "",
                WS_CHILD
                    | WS_VISIBLE
                    | WS_BORDER
                    | WS_VSCROLL
                    | WS_HSCROLL
                    | ES_MULTILINE
                    | ES_AUTOVSCROLL
                    | ES_AUTOHSCROLL
                    | ES_READONLY,
                340,
                86,
                736,
                574,
                instance,
                BROWSER_PREVIEW,
            )
        };
        let (ui_font, diff_font) = state
            .repository
            .gui_fonts()
            .unwrap_or_else(|_| (GuiFont::ui_default(), GuiFont::diff_default()));
        browser_fonts = unsafe { GuiFontHandles::new(window, &ui_font, &diff_font) };
        browser_fonts.apply_to_window(window, &[state.preview]);
        load_browser_files(&mut state, true, window);
    }
    unsafe { EnableWindow(parent, 0) };
    unsafe { ShowWindow(window, SW_SHOW) };
    unsafe { UpdateWindow(window) };
    let mut message = std::mem::MaybeUninit::<Message>::uninit();
    loop {
        if prompt.borrow().done {
            break;
        }
        let result = unsafe { GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            unsafe { EnableWindow(parent, 1) };
            return Err(io::Error::last_os_error());
        }
        let message = unsafe { message.assume_init_ref() };
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(())
}

fn load_browser_files(prompt: &mut BrowserPrompt, committed: bool, window: Handle) {
    let root = prompt.repository.root().to_path_buf();
    let revision = get_text(prompt.revision);
    let (sender, receiver) = mpsc::channel();
    let generation = start_browser_worker(prompt, receiver, "Loading files...");
    let window_address = window as usize;
    thread::spawn(move || {
        let result = Repository::open(root).and_then(|repository| {
            if committed {
                repository
                    .tree_files(revision.trim())
                    .map(|files| {
                        files
                            .into_iter()
                            .map(|file| BrowserFile {
                                path: file.path.clone(),
                                committed: Some(file),
                                is_submodule: false,
                            })
                            .collect()
                    })
                    .and_then(|mut files: Vec<BrowserFile>| {
                        files.extend(
                            repository
                                .tree_submodules(revision.trim())?
                                .into_iter()
                                .map(|file| BrowserFile {
                                    path: file.path.clone(),
                                    committed: Some(file),
                                    is_submodule: true,
                                }),
                        );
                        files.sort_by(|left, right| left.path.cmp(&right.path));
                        Ok(files)
                    })
            } else {
                let mut files = repository
                    .working_tree_files()?
                    .into_iter()
                    .map(|path| BrowserFile {
                        path,
                        committed: None,
                        is_submodule: false,
                    })
                    .collect::<Vec<_>>();
                for status in repository.status()? {
                    if status.is_submodule && !files.iter().any(|file| file.path == status.path) {
                        files.push(BrowserFile {
                            path: status.path,
                            committed: None,
                            is_submodule: true,
                        });
                    }
                }
                files.sort_by(|left, right| left.path.cmp(&right.path));
                Ok(files)
            }
        });
        let _ = sender.send(BrowserWorkerResult::Files {
            generation,
            committed,
            result,
        });
        unsafe { PostMessageW(window_address as Handle, WM_APP_WORKER, 0, 0) };
    });
}

fn start_browser_worker(
    prompt: &mut BrowserPrompt,
    receiver: Receiver<BrowserWorkerResult>,
    message: &str,
) -> u64 {
    prompt.worker_generation = prompt.worker_generation.wrapping_add(1);
    prompt.worker = Some(receiver);
    set_text(prompt.preview, message);
    prompt.worker_generation
}

fn handle_browser_worker(prompt: &mut BrowserPrompt, window: Handle) {
    let Some(receiver) = prompt.worker.as_ref() else {
        return;
    };
    let result = match receiver.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => {
            prompt.worker = None;
            set_text(prompt.preview, "Browser worker disconnected.");
            return;
        }
    };
    prompt.worker = None;
    match result {
        BrowserWorkerResult::Files {
            generation,
            committed,
            result,
        } if generation == prompt.worker_generation => match result {
            Ok(files) => {
                prompt.committed = committed;
                prompt.files = files;
                prompt.blame.clear();
                filter_browser_files(prompt);
                set_text(prompt.preview, "Select a file to preview.");
                unsafe {
                    EnableWindow(
                        GetDlgItem(window, BROWSER_BLAME as i32),
                        i32::from(committed),
                    );
                    EnableWindow(GetDlgItem(window, BROWSER_BLAME_PARENT as i32), 0);
                    EnableWindow(GetDlgItem(window, BROWSER_BLAME_HISTORY as i32), 0);
                    EnableWindow(GetDlgItem(window, BROWSER_COMMIT_DETAIL as i32), 0);
                    EnableWindow(GetDlgItem(window, BROWSER_OPEN_SUBMODULE as i32), 0);
                }
            }
            Err(error) => set_text(prompt.preview, &error.to_string()),
        },
        BrowserWorkerResult::Text { generation, result }
            if generation == prompt.worker_generation =>
        {
            match result {
                Ok(text) => set_multiline_text(prompt.preview, &text),
                Err(error) => set_text(prompt.preview, &error.to_string()),
            }
        }
        BrowserWorkerResult::Blame { generation, result }
            if generation == prompt.worker_generation =>
        {
            match result {
                Ok(lines) => {
                    prompt.blame = lines;
                    set_multiline_text(prompt.preview, &format_blame_lines(&prompt.blame));
                }
                Err(error) => set_text(prompt.preview, &error.to_string()),
            }
        }
        BrowserWorkerResult::Submodule {
            generation,
            repository,
            ..
        } if generation == prompt.worker_generation => match repository {
            Ok(repository) => {
                prompt.repository = repository;
                set_text(prompt.revision, "HEAD");
                set_text(prompt.filter, "");
                load_browser_files(prompt, false, window);
            }
            Err(error) => set_text(prompt.preview, &error.to_string()),
        },
        _ => {}
    }
}

fn filter_browser_files(prompt: &mut BrowserPrompt) {
    let filter = get_text(prompt.filter).to_ascii_lowercase();
    prompt.visible_files = prompt
        .files
        .iter()
        .enumerate()
        .filter(|(_, file)| {
            filter.is_empty()
                || file
                    .path
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .contains(&filter)
        })
        .map(|(index, _)| index)
        .collect();
    unsafe { SendMessageW(prompt.file_list, LB_RESETCONTENT, 0, 0) };
    for index in &prompt.visible_files {
        let label = wide(&prompt.files[*index].path.to_string_lossy());
        unsafe {
            SendMessageW(prompt.file_list, LB_ADDSTRING, 0, label.as_ptr() as isize);
        }
    }
}

fn show_browser_file(prompt: &mut BrowserPrompt) {
    let selected = unsafe { SendMessageW(prompt.file_list, LB_GETCURSEL, 0, 0) };
    let Some(file) = usize::try_from(selected)
        .ok()
        .and_then(|index| prompt.visible_files.get(index))
        .and_then(|index| prompt.files.get(*index))
        .cloned()
    else {
        return;
    };
    let root = prompt.repository.root().to_path_buf();
    let (sender, receiver) = mpsc::channel();
    let generation = start_browser_worker(prompt, receiver, "Loading preview...");
    let window = unsafe { GetParent(prompt.preview) as usize };
    let is_submodule = file.is_submodule;
    thread::spawn(move || {
        let result = Repository::open(root).and_then(|repository| {
            if file.is_submodule {
                let committed_metadata = file.committed.as_ref().map(|entry| {
                    format!(
                        "Snapshot commit: {}\nGitlink target: {}",
                        entry.commit_id, entry.object_id
                    )
                });
                let status = repository.open_submodule(&file.path).and_then(|nested| {
                    nested.status().map(|statuses| {
                        if statuses.is_empty() {
                            "Submodule working tree: clean".to_owned()
                        } else {
                            format!(
                                "Submodule working tree:\n{}",
                                statuses
                                    .into_iter()
                                    .map(|status| format!(
                                        "{}{}  {}",
                                        status.index_status,
                                        status.worktree_status,
                                        status.path.display()
                                    ))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            )
                        }
                    })
                });
                return Ok(match (committed_metadata, status) {
                    (Some(metadata), Ok(status)) => {
                        format!("Submodule '{}'\n{metadata}\n{status}", file.path.display())
                    }
                    (Some(metadata), Err(error)) => format!(
                        "Submodule '{}'\n{metadata}\nWorking tree unavailable: {error}",
                        file.path.display()
                    ),
                    (None, Ok(status)) => {
                        format!("Submodule '{}': {status}", file.path.display())
                    }
                    (None, Err(error)) => error.to_string(),
                });
            }
            let bytes = if let Some(committed) = file.committed {
                repository.blob_contents(&committed.object_id)
            } else {
                repository.working_tree_file_contents(&file.path)
            }?;
            if bytes.contains(&0) {
                Ok(format!("Binary file: {} bytes", bytes.len()))
            } else {
                String::from_utf8(bytes).map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Non-UTF-8 file: {} bytes ({error})", error.as_bytes().len()),
                    )
                })
            }
        });
        let _ = sender.send(BrowserWorkerResult::Text { generation, result });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
    prompt.blame.clear();
    let parent = unsafe { GetParent(prompt.preview) };
    unsafe {
        EnableWindow(GetDlgItem(parent, BROWSER_BLAME_PARENT as i32), 0);
        EnableWindow(GetDlgItem(parent, BROWSER_BLAME_HISTORY as i32), 0);
        EnableWindow(GetDlgItem(parent, BROWSER_COMMIT_DETAIL as i32), 0);
        EnableWindow(
            GetDlgItem(parent, BROWSER_OPEN_SUBMODULE as i32),
            i32::from(is_submodule),
        );
    }
}

fn open_browser_submodule(prompt: &mut BrowserPrompt, window: Handle) {
    let selected = unsafe { SendMessageW(prompt.file_list, LB_GETCURSEL, 0, 0) };
    let Some(file) = usize::try_from(selected)
        .ok()
        .and_then(|index| prompt.visible_files.get(index))
        .and_then(|index| prompt.files.get(*index))
        .filter(|file| file.is_submodule)
        .cloned()
    else {
        set_text(prompt.preview, "Select a submodule first.");
        return;
    };
    let root = prompt.repository.root().to_path_buf();
    let path = file.path.clone();
    let (sender, receiver) = mpsc::channel();
    let generation = start_browser_worker(prompt, receiver, "Opening submodule...");
    let window_address = window as usize;
    thread::spawn(move || {
        let repository =
            Repository::open(root).and_then(|repository| repository.open_submodule(&path));
        let _ = sender.send(BrowserWorkerResult::Submodule {
            generation,
            repository,
        });
        unsafe { PostMessageW(window_address as Handle, WM_APP_WORKER, 0, 0) };
    });
}

fn show_browser_blame(prompt: &mut BrowserPrompt) {
    let selected = unsafe { SendMessageW(prompt.file_list, LB_GETCURSEL, 0, 0) };
    let Some(file) = usize::try_from(selected)
        .ok()
        .and_then(|index| prompt.visible_files.get(index))
        .and_then(|index| prompt.files.get(*index))
        .cloned()
    else {
        set_text(prompt.preview, "Select a committed file first.");
        return;
    };
    let Some(committed) = file.committed else {
        set_text(
            prompt.preview,
            "Blame is available only for committed files.",
        );
        return;
    };
    let root = prompt.repository.root().to_path_buf();
    let (sender, receiver) = mpsc::channel();
    let generation = start_browser_worker(prompt, receiver, "Loading blame...");
    let window = unsafe { GetParent(prompt.preview) as usize };
    thread::spawn(move || {
        let result = Repository::open(root)
            .and_then(|repository| repository.blame_file(&committed.commit_id, &committed.path));
        let _ = sender.send(BrowserWorkerResult::Blame { generation, result });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
    let parent = unsafe { GetParent(prompt.preview) };
    unsafe {
        EnableWindow(GetDlgItem(parent, BROWSER_BLAME_PARENT as i32), 1);
        EnableWindow(GetDlgItem(parent, BROWSER_BLAME_HISTORY as i32), 1);
        EnableWindow(GetDlgItem(parent, BROWSER_COMMIT_DETAIL as i32), 1);
    }
}

fn selected_blame_index(text: &str, utf16_caret: usize) -> usize {
    let mut offset = 0;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let end = offset + line.encode_utf16().count();
        if utf16_caret < end {
            return index;
        }
        offset = end;
    }
    text.split_inclusive('\n').count().saturating_sub(1)
}

fn selected_blame_line(prompt: &BrowserPrompt) -> Option<&BlameLine> {
    let mut start = 0u32;
    let mut end = 0u32;
    unsafe {
        SendMessageW(
            prompt.preview,
            EM_GETSEL,
            (&mut start as *mut u32) as usize,
            (&mut end as *mut u32) as isize,
        )
    };
    let _ = end;
    prompt.blame.get(selected_blame_index(
        &get_text(prompt.preview),
        start as usize,
    ))
}

fn show_browser_blame_parent(prompt: &mut BrowserPrompt) {
    let Some(line) = selected_blame_line(prompt).cloned() else {
        set_text(prompt.preview, "Place the caret on a blame line first.");
        return;
    };
    match prompt.repository.blame_parent(&line) {
        Ok(parent) => {
            prompt.blame = parent.lines;
            set_multiline_text(prompt.preview, &format_blame_lines(&prompt.blame));
        }
        Err(error) => set_text(prompt.preview, &error.to_string()),
    }
}

fn show_browser_blame_history(prompt: &mut BrowserPrompt) {
    let Some(line) = selected_blame_line(prompt).cloned() else {
        set_text(prompt.preview, "Place the caret on a blame line first.");
        return;
    };
    let root = prompt.repository.root().to_path_buf();
    let (sender, receiver) = mpsc::channel();
    let generation = start_browser_worker(prompt, receiver, "Loading nearby history...");
    let window = unsafe { GetParent(prompt.preview) as usize };
    thread::spawn(move || {
        let result = Repository::open(root).and_then(|repository| {
            repository
                .blame_history_commits(&line.commit_id)
                .map(|(radius, commits)| {
                    let heading = format!("Nearby commits ({radius} day radius)\r\n");
                    let rows = commits
                        .into_iter()
                        .map(|commit| {
                            format!(
                                "{}  {}  {:<20}  {}{}",
                                commit.date,
                                commit.short_hash,
                                commit.author,
                                commit.subject,
                                if commit.hash == line.commit_id {
                                    "  <-- attributed commit"
                                } else {
                                    ""
                                }
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\r\n");
                    heading + &rows
                })
        });
        let _ = sender.send(BrowserWorkerResult::Text { generation, result });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
}

fn show_browser_commit_detail(prompt: &mut BrowserPrompt) {
    let Some(line) = selected_blame_line(prompt).cloned() else {
        set_text(prompt.preview, "Place the caret on a blame line first.");
        return;
    };
    let root = prompt.repository.root().to_path_buf();
    let (sender, receiver) = mpsc::channel();
    let generation = start_browser_worker(prompt, receiver, "Loading commit detail...");
    let window = unsafe { GetParent(prompt.preview) as usize };
    thread::spawn(move || {
        let result =
            Repository::open(root).and_then(|repository| repository.commit_diff(&line.commit_id));
        let _ = sender.send(BrowserWorkerResult::Text { generation, result });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
}

fn format_blame_lines(lines: &[BlameLine]) -> String {
    lines
        .iter()
        .map(|line| {
            format!(
                "{:>5}  {:10}  {:<18}  {}",
                line.line_number,
                &line.commit_id[..line.commit_id.len().min(10)],
                line.author,
                line.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn resize_browser_prompt(window: Handle, dimensions: isize) {
    let width = (dimensions as u32 & 0xffff) as i32;
    let height = ((dimensions as u32 >> 16) & 0xffff) as i32;
    unsafe {
        MoveWindow(
            GetDlgItem(window, BROWSER_CLOSE as i32),
            (width - 100).max(1216),
            12,
            88,
            28,
            1,
        );
        MoveWindow(
            GetDlgItem(window, BROWSER_FILE_LIST as i32),
            12,
            86,
            320,
            (height - 98).max(100),
            1,
        );
        MoveWindow(
            GetDlgItem(window, BROWSER_PREVIEW as i32),
            340,
            86,
            (width - 352).max(120),
            (height - 98).max(100),
            1,
        );
    }
}

unsafe fn options_prompt(
    parent: Handle,
    options: GuiBehaviorOptions,
    global_options: Option<GuiBehaviorOptions>,
    fonts: (GuiFont, GuiFont),
) -> io::Result<Option<OptionsResult>> {
    let prompt = Box::new(RefCell::new(OptionsPrompt {
        prune: null_mut(),
        trust_mtime: null_mut(),
        warn_detached: null_mut(),
        whole_file: null_mut(),
        context: null_mut(),
        show_untracked: null_mut(),
        autosize: null_mut(),
        textconv: null_mut(),
        user_name: null_mut(),
        user_email: null_mut(),
        merge_tool: null_mut(),
        diff_opts: null_mut(),
        browser: null_mut(),
        branch_template: null_mut(),
        spelling: null_mut(),
        commit_width: null_mut(),
        merge_summary: null_mut(),
        merge_verbosity: null_mut(),
        merge_diffstat: null_mut(),
        global: null_mut(),
        ui_font_family: null_mut(),
        ui_font_size: null_mut(),
        diff_font_family: null_mut(),
        diff_font_size: null_mut(),
        fonts,
        repository_values: options.clone(),
        global_values: global_options,
        showing_global: false,
        done: false,
        values: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustOptionsPrompt");
    let title = wide("Repository Options");
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            300,
            180,
            900,
            920,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<OptionsPrompt>)
                .cast_mut()
                .cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        state.prune = unsafe {
            create_control(
                window,
                "BUTTON",
                "Prune tracking branches during fetch",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                20,
                20,
                500,
                28,
                instance,
                OPTIONS_PRUNE,
            )
        };
        state.trust_mtime = unsafe {
            create_control(
                window,
                "BUTTON",
                "Trust file modification timestamps during rescan",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                20,
                56,
                500,
                28,
                instance,
                OPTIONS_TRUST_MTIME,
            )
        };
        state.warn_detached = unsafe {
            create_control(
                window,
                "BUTTON",
                "Warn before committing on a detached HEAD",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                20,
                92,
                500,
                28,
                instance,
                OPTIONS_WARN_DETACHED,
            )
        };
        state.whole_file = unsafe {
            create_control(
                window,
                "BUTTON",
                "Always show the entire file in diffs",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                20,
                128,
                500,
                28,
                instance,
                OPTIONS_WHOLE_FILE,
            )
        };
        let _context_label = unsafe {
            create_control(
                window,
                "STATIC",
                "Diff context lines (0-99)",
                WS_CHILD | WS_VISIBLE,
                20,
                174,
                220,
                24,
                instance,
                0,
            )
        };
        state.context = unsafe {
            create_control(
                window,
                "EDIT",
                &options.diff_context_lines.to_string(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                248,
                170,
                72,
                28,
                instance,
                OPTIONS_CONTEXT,
            )
        };
        let checkbox = |label, y, id| unsafe {
            create_control(
                window,
                "BUTTON",
                label,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                20,
                y,
                500,
                28,
                instance,
                id,
            )
        };
        state.show_untracked = checkbox("Show untracked files", 210, OPTIONS_SHOW_UNTRACKED);
        state.autosize = checkbox("Autosize file lists", 244, OPTIONS_AUTOSIZE);
        state.textconv = checkbox("Enable textconv previews", 278, OPTIONS_TEXTCONV);
        for (label, value, y, id, target) in [
            (
                "User name",
                options.user_name.clone(),
                322,
                OPTIONS_USER_NAME,
                0,
            ),
            (
                "User email",
                options.user_email.clone(),
                356,
                OPTIONS_USER_EMAIL,
                1,
            ),
            (
                "GUI merge tool",
                options.merge_tool.clone(),
                390,
                OPTIONS_MERGE_TOOL,
                2,
            ),
            (
                "Diff options",
                options.diff_opts.clone(),
                424,
                OPTIONS_DIFF_OPTS,
                3,
            ),
            (
                "Browser command",
                options.browser_command.clone(),
                458,
                OPTIONS_BROWSER,
                4,
            ),
            (
                "Branch template",
                options.new_branch_template.clone(),
                492,
                OPTIONS_BRANCH_TEMPLATE,
                5,
            ),
            (
                "Spelling dictionary",
                options.spelling_dictionary.clone(),
                526,
                OPTIONS_SPELLING,
                6,
            ),
            (
                "Commit width (0-99)",
                options.commit_message_width.to_string(),
                560,
                OPTIONS_COMMIT_WIDTH,
                7,
            ),
        ] {
            let _label = unsafe {
                create_control(
                    window,
                    "STATIC",
                    label,
                    WS_CHILD | WS_VISIBLE,
                    20,
                    y,
                    130,
                    24,
                    instance,
                    0,
                )
            };
            let control = unsafe {
                create_control(
                    window,
                    "EDIT",
                    &value,
                    WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                    160,
                    y,
                    380,
                    28,
                    instance,
                    id,
                )
            };
            match target {
                0 => state.user_name = control,
                1 => state.user_email = control,
                2 => state.merge_tool = control,
                3 => state.diff_opts = control,
                4 => state.browser = control,
                5 => state.branch_template = control,
                6 => state.spelling = control,
                _ => state.commit_width = control,
            }
        }
        state.merge_summary = checkbox("Merge summary", 600, OPTIONS_MERGE_SUMMARY);
        state.merge_diffstat = checkbox("Merge diffstat", 634, OPTIONS_MERGE_DIFFSTAT);
        let _verbosity_label = unsafe {
            create_control(
                window,
                "STATIC",
                "Merge verbosity (1-5)",
                WS_CHILD | WS_VISIBLE,
                20,
                674,
                180,
                24,
                instance,
                0,
            )
        };
        state.merge_verbosity = unsafe {
            create_control(
                window,
                "EDIT",
                &options.merge_verbosity.to_string(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                210,
                670,
                72,
                28,
                instance,
                OPTIONS_MERGE_VERBOSITY,
            )
        };
        for (control, checked) in [
            (state.prune, options.prune_during_fetch),
            (state.trust_mtime, options.trust_modification_time),
            (state.warn_detached, options.warn_detached_commit),
            (state.whole_file, options.diff_whole_file),
            (state.show_untracked, options.show_untracked),
            (state.autosize, options.autosize_file_lists),
            (state.textconv, options.textconv),
            (state.merge_summary, options.merge_summary),
            (state.merge_diffstat, options.merge_diffstat),
        ] {
            unsafe {
                SendMessageW(control, BM_SETCHECK, usize::from(checked), 0);
            }
        }
        state.global = checkbox(
            "Edit global defaults (all repositories)",
            716,
            OPTIONS_GLOBAL,
        );
        if state.global_values.is_none() {
            unsafe { EnableWindow(state.global, 0) };
        }
        let static_text = |text: &str, x, y, width| unsafe {
            create_control(
                window,
                "STATIC",
                text,
                WS_CHILD | WS_VISIBLE,
                x,
                y,
                width,
                24,
                instance,
                0,
            )
        };
        let edit = |text: &str, x, y, width, id| unsafe {
            create_control(
                window,
                "EDIT",
                text,
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                x,
                y,
                width,
                28,
                instance,
                id,
            )
        };
        // Like Tcl Git GUI, fonts live in global config and are not repository options.
        static_text("Global fonts (all repositories)", 580, 20, 290);
        static_text("Main font family / size", 580, 56, 290);
        let (ui_font, diff_font) = state.fonts.clone();
        state.ui_font_family = edit(&ui_font.family, 580, 84, 210, OPTIONS_UI_FONT_FAMILY);
        state.ui_font_size = edit(&ui_font.size.to_string(), 800, 84, 60, OPTIONS_UI_FONT_SIZE);
        static_text("Diff/Console font family / size", 580, 124, 290);
        state.diff_font_family = edit(&diff_font.family, 580, 152, 210, OPTIONS_DIFF_FONT_FAMILY);
        state.diff_font_size = edit(
            &diff_font.size.to_string(),
            800,
            152,
            60,
            OPTIONS_DIFF_FONT_SIZE,
        );
        static_text("Sizes: points (6-72), or negative pixels.", 580, 192, 290);
        let _save = unsafe {
            create_control(
                window,
                "BUTTON",
                "Save",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                336,
                760,
                92,
                30,
                instance,
                OPTIONS_SAVE,
            )
        };
        let _cancel = unsafe {
            create_control(
                window,
                "BUTTON",
                "Cancel",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                436,
                760,
                92,
                30,
                instance,
                OPTIONS_CANCEL,
            )
        };
    }
    unsafe { show_modal(parent, window) };
    unsafe { UpdateWindow(window) };
    let mut message = std::mem::MaybeUninit::<Message>::uninit();
    loop {
        if prompt.borrow().done {
            break;
        }
        let result = unsafe { GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            unsafe { EnableWindow(parent, 1) };
            return Err(io::Error::last_os_error());
        }
        let message = unsafe { message.assume_init_ref() };
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().values.take())
}

unsafe fn checkout_prompt(
    parent: Handle,
    choices: Vec<RevisionChoice>,
) -> io::Result<Option<(RevisionKind, String)>> {
    unsafe {
        named_value_prompt(
            parent,
            choices,
            "Checkout Branch",
            "Revision Expression",
            "Checkout",
        )
    }
}

unsafe fn named_value_prompt(
    parent: Handle,
    choices: Vec<RevisionChoice>,
    title: &str,
    input_label: &str,
    action_label: &str,
) -> io::Result<Option<(RevisionKind, String)>> {
    let picker = !choices.is_empty();
    let initial = if choices
        .iter()
        .any(|choice| choice.kind == RevisionKind::Local)
    {
        RevisionKind::Local
    } else if choices
        .iter()
        .any(|choice| choice.kind == RevisionKind::Tracking)
    {
        RevisionKind::Tracking
    } else if choices
        .iter()
        .any(|choice| choice.kind == RevisionKind::Tag)
    {
        RevisionKind::Tag
    } else {
        RevisionKind::Expression
    };
    let prompt = Box::new(RefCell::new(CheckoutPrompt {
        list: null_mut(),
        expression: null_mut(),
        kind: initial,
        choices,
        visible: Vec::new(),
        done: false,
        value: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustCheckoutPrompt");
    let title = wide(title);
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            420,
            190,
            580,
            if picker { 560 } else { 190 },
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<CheckoutPrompt>)
                .cast_mut()
                .cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        if picker {
            for (id, text, kind) in [
                (CHECKOUT_LOCAL, "Local Branch", RevisionKind::Local),
                (CHECKOUT_TRACKING, "Tracking Branch", RevisionKind::Tracking),
                (CHECKOUT_TAG, "Tag", RevisionKind::Tag),
                (
                    CHECKOUT_EXPRESSION,
                    "Revision Expression",
                    RevisionKind::Expression,
                ),
            ] {
                let y = 16
                    + [
                        RevisionKind::Local,
                        RevisionKind::Tracking,
                        RevisionKind::Tag,
                    ]
                    .iter()
                    .position(|candidate| *candidate == kind)
                    .unwrap_or(3) as i32
                        * 34;
                let control = unsafe {
                    create_control(
                        window,
                        "BUTTON",
                        text,
                        WS_CHILD | WS_VISIBLE | WS_TABSTOP | 0x0009,
                        18,
                        y,
                        190,
                        28,
                        instance,
                        id,
                    )
                };
                if kind == initial {
                    unsafe { SendMessageW(control, BM_SETCHECK, BST_CHECKED as usize, 0) };
                }
            }
        } else {
            let label = unsafe {
                create_control(
                    window,
                    "STATIC",
                    input_label,
                    WS_CHILD | WS_VISIBLE,
                    18,
                    18,
                    532,
                    24,
                    instance,
                    0,
                )
            };
            debug_assert!(!label.is_null());
        }
        state.expression = unsafe {
            create_control(
                window,
                "EDIT",
                "",
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                if picker { 220 } else { 18 },
                if picker { 118 } else { 48 },
                if picker { 330 } else { 532 },
                28,
                instance,
                CHECKOUT_TEXT,
            )
        };
        unsafe {
            EnableWindow(
                state.expression,
                i32::from(initial == RevisionKind::Expression),
            )
        };
        if picker {
            state.list = unsafe {
                create_control(
                    window,
                    "LISTBOX",
                    "",
                    WS_CHILD
                        | WS_VISIBLE
                        | WS_BORDER
                        | WS_TABSTOP
                        | WS_VSCROLL
                        | LBS_NOTIFY
                        | LBS_NOINTEGRALHEIGHT,
                    18,
                    166,
                    532,
                    280,
                    instance,
                    CHECKOUT_LIST,
                )
            };
            populate_checkout_list(&mut state);
        }
        let ok_label = action_label.to_owned();
        for (id, text, x) in [
            (CHECKOUT_OK, ok_label.as_str(), 332),
            (CHECKOUT_CANCEL, "Cancel", 442),
        ] {
            unsafe {
                create_control(
                    window,
                    "BUTTON",
                    text,
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                    x,
                    if picker { 466 } else { 96 },
                    108,
                    32,
                    instance,
                    id,
                )
            };
        }
    }
    unsafe { show_modal(parent, window) };
    unsafe { UpdateWindow(window) };
    let mut message = std::mem::MaybeUninit::<Message>::uninit();
    loop {
        if prompt.borrow().done {
            break;
        }
        let result = unsafe { GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            unsafe { EnableWindow(parent, 1) };
            return Err(io::Error::last_os_error());
        }
        let message = unsafe { message.assume_init_ref() };
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().value.take())
}

unsafe fn rename_branch_prompt(
    parent: Handle,
    branches: Vec<String>,
    current: &str,
    template: String,
) -> io::Result<Option<(String, String)>> {
    let prompt = Box::new(RefCell::new(RenameBranchPrompt {
        old: null_mut(),
        new: null_mut(),
        branches,
        done: false,
        values: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustRenameBranchPrompt");
    let title = wide("Rename Branch");
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            360,
            240,
            520,
            250,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<RenameBranchPrompt>)
                .cast_mut()
                .cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        for (text, y) in [("Branch:", 24), ("New Name:", 70)] {
            unsafe {
                create_control(
                    window,
                    "STATIC",
                    text,
                    WS_CHILD | WS_VISIBLE,
                    20,
                    y,
                    100,
                    24,
                    instance,
                    0,
                )
            };
        }
        state.old = unsafe {
            create_control(
                window,
                "COMBOBOX",
                "",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST,
                130,
                20,
                350,
                200,
                instance,
                RENAME_OLD,
            )
        };
        for (index, branch) in state.branches.iter().enumerate() {
            let label = wide(branch);
            unsafe { SendMessageW(state.old, CB_ADDSTRING, 0, label.as_ptr() as isize) };
            if branch == current {
                unsafe { SendMessageW(state.old, CB_SETCURSEL, index, 0) };
            }
        }
        state.new = unsafe {
            create_control(
                window,
                "EDIT",
                &template,
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                130,
                66,
                350,
                28,
                instance,
                RENAME_NEW,
            )
        };
        for (id, text, x) in [(RENAME_OK, "Rename", 280), (RENAME_CANCEL, "Cancel", 390)] {
            unsafe {
                create_control(
                    window,
                    "BUTTON",
                    text,
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                    x,
                    132,
                    90,
                    30,
                    instance,
                    id,
                )
            };
        }
    }
    unsafe { show_modal(parent, window) };
    unsafe { UpdateWindow(window) };
    let mut message = std::mem::MaybeUninit::<Message>::uninit();
    loop {
        if prompt.borrow().done {
            break;
        }
        let result = unsafe { GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            unsafe { EnableWindow(parent, 1) };
            return Err(io::Error::last_os_error());
        }
        let message = unsafe { message.assume_init_ref() };
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().values.take())
}

unsafe fn remote_prompt(parent: Handle) -> io::Result<Option<(String, String)>> {
    let prompt = Box::new(RefCell::new(RemotePrompt {
        name: null_mut(),
        url: null_mut(),
        done: false,
        values: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustRemotePrompt");
    let title = wide("Add Remote");
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            250,
            200,
            540,
            190,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<RemotePrompt>).cast_mut().cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        let _name_label = unsafe {
            create_control(
                window,
                "STATIC",
                "Name",
                WS_CHILD | WS_VISIBLE,
                16,
                16,
                80,
                24,
                instance,
                0,
            )
        };
        state.name = unsafe {
            create_control(
                window,
                "EDIT",
                "",
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                96,
                16,
                420,
                28,
                instance,
                PROMPT_NAME,
            )
        };
        let _url_label = unsafe {
            create_control(
                window,
                "STATIC",
                "URL / Path",
                WS_CHILD | WS_VISIBLE,
                16,
                52,
                80,
                24,
                instance,
                0,
            )
        };
        state.url = unsafe {
            create_control(
                window,
                "EDIT",
                "",
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                96,
                52,
                420,
                28,
                instance,
                PROMPT_URL,
            )
        };
        let _ok = unsafe {
            create_control(
                window,
                "BUTTON",
                "Add",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                320,
                96,
                92,
                30,
                instance,
                PROMPT_OK,
            )
        };
        let _cancel = unsafe {
            create_control(
                window,
                "BUTTON",
                "Cancel",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                424,
                96,
                92,
                30,
                instance,
                PROMPT_CANCEL,
            )
        };
    }
    unsafe { show_modal(parent, window) };
    unsafe { UpdateWindow(window) };
    let mut message = std::mem::MaybeUninit::<Message>::uninit();
    loop {
        if prompt.borrow().done {
            break;
        }
        let result = unsafe { GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            unsafe { EnableWindow(parent, 1) };
            return Err(io::Error::last_os_error());
        }
        let message = unsafe { message.assume_init_ref() };
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().values.take())
}

fn selected_tool(app: &App) -> Option<GuiTool> {
    let selected = unsafe { SendMessageW(tool_list(app), CB_GETCURSEL, 0, 0) };
    usize::try_from(selected)
        .ok()
        .and_then(|index| app.gui_tools.get(index))
        .cloned()
}

unsafe fn run_gui_tool(app: &mut App) {
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A background operation is already running.",
        );
        return;
    }
    let Some(tool) = selected_tool(app) else {
        set_text(app.status_text, "Select a configured GUI tool first.");
        return;
    };
    unsafe { run_gui_tool_value(app, tool) };
}

unsafe fn run_gui_tool_value(app: &mut App, tool: GuiTool) {
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A background operation is already running.",
        );
        return;
    }
    let selected_file = app
        .selected_file
        .as_ref()
        .map(|selection| selection.path.clone());
    if tool.needs_file && selected_file.is_none() {
        set_text(app.status_text, "Select a file before running this tool.");
        return;
    }
    let parent = unsafe { GetParent(app.staged_list) };
    let prompt_values = if tool.arg_prompt.is_some() || tool.rev_prompt.is_some() {
        let revisions = match tool_revision_candidates(app, &tool) {
            Ok(revisions) => revisions,
            Err(error) => {
                set_text(app.status_text, &error.to_string());
                return;
            }
        };
        match unsafe { tool_prompt(parent, &tool, revisions) } {
            Ok(Some(values)) => Some(values),
            Ok(None) => return,
            Err(error) => {
                set_text(app.status_text, &error.to_string());
                return;
            }
        }
    } else {
        None
    };
    if prompt_values.is_none() && (tool.confirm || tool.prompt.is_some()) {
        let prompt = tool
            .prompt
            .as_deref()
            .unwrap_or("Run this configured tool?");
        let prompt = wide(prompt);
        let caption = wide(tool.title.as_deref().unwrap_or(&tool.name));
        let answer = unsafe {
            MessageBoxW(
                parent,
                prompt.as_ptr(),
                caption.as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            )
        };
        if answer != IDYES {
            return;
        }
    }
    let root = app.repository.root().to_path_buf();
    let branch = app.current_head.clone();
    let command = match resolve_gui_tool(app, &tool.command) {
        Ok(command) => command,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let no_rescan = tool.no_rescan;
    let tool_name = tool.name.clone();
    let filename = selected_file
        .as_deref()
        .map(PathBuf::from)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    let filenames = filename.clone();
    let args = prompt_values
        .as_ref()
        .map(|values| values.args.clone())
        .unwrap_or_default();
    let revision = prompt_values
        .as_ref()
        .map(|values| values.revision.clone())
        .unwrap_or_default();
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.staged_list) } as usize;
    thread::spawn(move || {
        let result = (|| {
            let repository = Repository::open(root)?;
            let output = repository.run_gui_tool(
                &tool, &command, &filename, &filenames, &branch, &args, &revision,
            )?;
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            let details = [stdout.as_str(), stderr.as_str()]
                .into_iter()
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            if !output.status.success() {
                return Err(io::Error::other(if details.is_empty() {
                    format!("GUI tool '{}' failed with {}", tool.name, output.status)
                } else {
                    format!("GUI tool '{}' failed: {details}", tool.name)
                }));
            }
            Ok(if details.is_empty() {
                format!("GUI tool '{}' completed.", tool.name)
            } else {
                format!("GUI tool '{}': {details}", tool.name)
            })
        })();
        let _ = sender.send(WorkerResult {
            result,
            refresh: !no_rescan,
            preview: None,
            completion: None,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
    app.worker = Some(receiver);
    app.worker_token = None;
    app.worker_cancellable = false;
    set_text(app.status_text, &format!("Running tool '{tool_name}'..."));
    unsafe { update_actions(app) };
}

unsafe fn add_gui_tool(app: &mut App) {
    let parent = unsafe { GetParent(app.staged_list) };
    let values = match unsafe { add_tool_prompt(parent) } {
        Ok(Some(values)) => values,
        Ok(None) => return,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    unsafe {
        start_local_mutation(
            app,
            LocalMutation::AddGuiTool {
                tool: values.0,
                global: values.1,
            },
        )
    };
}

unsafe fn remove_gui_tool(app: &mut App) {
    let Some(tool) = selected_tool(app) else {
        set_text(app.status_text, "Select a configured GUI tool first.");
        return;
    };
    let scope = match app.repository.gui_tool_config_scopes() {
        Ok(scopes) => scopes
            .into_iter()
            .find(|scope| scope.name.eq_ignore_ascii_case(&tool.name)),
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let Some(scope) = scope else {
        set_text(
            app.status_text,
            "The selected tool has no removable configuration.",
        );
        return;
    };
    if !scope.local && !scope.global {
        set_text(
            app.status_text,
            "System-defined Git GUI tools cannot be removed.",
        );
        return;
    }
    let prompt = wide(&format!(
        "Remove Git GUI tool '{}'? This removes its local and global configuration sections.",
        tool.name
    ));
    let caption = wide("Confirm Tool Removal");
    let parent = unsafe { GetParent(app.staged_list) };
    let answer = unsafe {
        MessageBoxW(
            parent,
            prompt.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if answer != IDYES {
        return;
    }
    unsafe { start_local_mutation(app, LocalMutation::RemoveGuiTool(tool.name)) };
}

unsafe fn add_tool_prompt(parent: Handle) -> io::Result<Option<(GuiTool, bool)>> {
    let prompt = Box::new(RefCell::new(AddToolPrompt {
        name: null_mut(),
        command: null_mut(),
        global: null_mut(),
        confirm: null_mut(),
        needs_file: null_mut(),
        no_console: null_mut(),
        no_rescan: null_mut(),
        arg_prompt: null_mut(),
        rev_prompt: null_mut(),
        done: false,
        values: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustAddToolPrompt");
    let title = wide("Add Git GUI Tool");
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            300,
            150,
            620,
            480,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<AddToolPrompt>)
                .cast_mut()
                .cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        let fields = [
            ("Name (use / for submenu)", TOOL_ADD_NAME),
            ("Command", TOOL_ADD_COMMAND),
        ];
        for (index, (label, id)) in fields.into_iter().enumerate() {
            let y = 18 + index as i32 * 48;
            let _label = unsafe {
                create_control(
                    window,
                    "STATIC",
                    label,
                    WS_CHILD | WS_VISIBLE,
                    16,
                    y,
                    180,
                    24,
                    instance,
                    0,
                )
            };
            let control = unsafe {
                create_control(
                    window,
                    "EDIT",
                    "",
                    WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                    204,
                    y,
                    388,
                    28,
                    instance,
                    id,
                )
            };
            if id == TOOL_ADD_NAME {
                state.name = control;
            } else {
                state.command = control;
            }
        }
        let create_checkbox = |label: &str, id: u16, index: i32| unsafe {
            create_control(
                window,
                "BUTTON",
                label,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                24,
                112 + index * 34,
                560,
                28,
                instance,
                id,
            )
        };
        state.global = create_checkbox("Add globally", TOOL_ADD_GLOBAL, 0);
        state.confirm = create_checkbox("Show a dialog before running", TOOL_ADD_CONFIRM, 1);
        state.needs_file = create_checkbox("Require selected file", TOOL_ADD_NEEDS_FILE, 2);
        state.no_console = create_checkbox("Run silently", TOOL_ADD_NO_CONSOLE, 3);
        state.no_rescan = create_checkbox("Do not rescan after running", TOOL_ADD_NO_RESCAN, 4);
        state.arg_prompt =
            create_checkbox("Prompt for additional arguments", TOOL_ADD_ARG_PROMPT, 5);
        state.rev_prompt = create_checkbox("Prompt for revision", TOOL_ADD_REV_PROMPT, 6);
        let _ok = unsafe {
            create_control(
                window,
                "BUTTON",
                "Add",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                380,
                390,
                100,
                30,
                instance,
                TOOL_ADD_OK,
            )
        };
        let _cancel = unsafe {
            create_control(
                window,
                "BUTTON",
                "Cancel",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                492,
                390,
                100,
                30,
                instance,
                TOOL_ADD_CANCEL,
            )
        };
    }
    unsafe { show_modal(parent, window) };
    unsafe { UpdateWindow(window) };
    let mut message = std::mem::MaybeUninit::<Message>::uninit();
    loop {
        if prompt.borrow().done {
            break;
        }
        let result = unsafe { GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            unsafe { EnableWindow(parent, 1) };
            return Err(io::Error::last_os_error());
        }
        let message = unsafe { message.assume_init_ref() };
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().values.take())
}

unsafe fn tool_prompt(
    parent: Handle,
    tool: &GuiTool,
    revisions: Vec<String>,
) -> io::Result<Option<ToolPromptValues>> {
    let prompt = Box::new(RefCell::new(ToolPrompt {
        args: null_mut(),
        revision: null_mut(),
        has_revision: tool.rev_prompt.is_some(),
        done: false,
        values: None,
        revisions,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustToolPrompt");
    let title = wide(&format!(
        "Run Tool '{}'",
        tool.title.as_deref().unwrap_or(&tool.name)
    ));
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            280,
            220,
            620,
            250,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<ToolPrompt>).cast_mut().cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        let description = tool
            .prompt
            .clone()
            .unwrap_or_else(|| format!("Run command: {}", tool.command));
        let _description = unsafe {
            create_control(
                window,
                "STATIC",
                &description,
                WS_CHILD | WS_VISIBLE,
                16,
                12,
                572,
                34,
                instance,
                0,
            )
        };
        let mut y = 52;
        if let Some(label) = tool.arg_prompt.as_deref() {
            let label = tool_prompt_label(label, "Arguments");
            let _label = unsafe {
                create_control(
                    window,
                    "STATIC",
                    label,
                    WS_CHILD | WS_VISIBLE,
                    16,
                    y,
                    116,
                    24,
                    instance,
                    0,
                )
            };
            state.args = unsafe {
                create_control(
                    window,
                    "EDIT",
                    "",
                    WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                    136,
                    y,
                    452,
                    28,
                    instance,
                    TOOL_PROMPT_ARGS,
                )
            };
            y += 40;
        }
        if let Some(label) = tool.rev_prompt.as_deref() {
            let label = tool_prompt_label(label, "Revision");
            let _label = unsafe {
                create_control(
                    window,
                    "STATIC",
                    label,
                    WS_CHILD | WS_VISIBLE,
                    16,
                    y,
                    116,
                    24,
                    instance,
                    0,
                )
            };
            state.revision = unsafe {
                create_control(
                    window,
                    "COMBOBOX",
                    "HEAD",
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWN,
                    136,
                    y,
                    452,
                    28,
                    instance,
                    TOOL_PROMPT_REVISION,
                )
            };
            for revision in &state.revisions {
                let value = wide(revision);
                unsafe {
                    SendMessageW(state.revision, CB_ADDSTRING, 0, value.as_ptr() as isize);
                }
            }
        }
        let _ok = unsafe {
            create_control(
                window,
                "BUTTON",
                "Run",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                392,
                166,
                92,
                30,
                instance,
                TOOL_PROMPT_OK,
            )
        };
        let _cancel = unsafe {
            create_control(
                window,
                "BUTTON",
                "Cancel",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                496,
                166,
                92,
                30,
                instance,
                TOOL_PROMPT_CANCEL,
            )
        };
    }
    unsafe { show_modal(parent, window) };
    unsafe { UpdateWindow(window) };
    let mut message = std::mem::MaybeUninit::<Message>::uninit();
    loop {
        if prompt.borrow().done {
            break;
        }
        let result = unsafe { GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0) };
        if result == 0 {
            break;
        }
        if result == -1 {
            unsafe { EnableWindow(parent, 1) };
            return Err(io::Error::last_os_error());
        }
        let message = unsafe { message.assume_init_ref() };
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().values.take())
}

fn tool_prompt_label<'a>(configured: &'a str, default: &'a str) -> &'a str {
    if matches!(
        configured.trim().to_ascii_lowercase().as_str(),
        "yes" | "true" | "1"
    ) {
        default
    } else {
        configured
    }
}

fn tool_revision_candidates(app: &App, tool: &GuiTool) -> io::Result<Vec<String>> {
    if tool.rev_unmerged {
        return app.repository.unmerged_revisions();
    }
    let mut revisions = vec!["HEAD".to_owned()];
    revisions.extend(app.repository.branches()?);
    revisions.extend(
        app.repository
            .remote_tracking_branches()?
            .into_iter()
            .map(|reference| {
                reference
                    .strip_prefix("refs/remotes/")
                    .unwrap_or(&reference)
                    .to_owned()
            }),
    );
    revisions.extend(app.repository.tags()?);
    revisions.sort();
    revisions.dedup();
    Ok(revisions)
}

fn normalize_tool_revision_value(value: &str) -> String {
    value
        .strip_prefix("refs/heads/")
        .or_else(|| value.strip_prefix("refs/remotes/"))
        .or_else(|| value.strip_prefix("refs/tags/"))
        .unwrap_or(value)
        .to_owned()
}

unsafe fn handle_worker_result(app: &mut App) {
    let Some(receiver) = app.worker.as_ref() else {
        return;
    };
    match receiver.try_recv() {
        Ok(result) => {
            let should_refresh = result.refresh;
            let preview = result.preview;
            let completion = result.completion;
            app.worker = None;
            app.worker_token = None;
            app.worker_cancellable = false;
            let success = result.result.is_ok();
            let message = result
                .result
                .map_err(|error| error.to_string())
                .unwrap_or_else(|error| error);
            unsafe { update_actions(app) };
            let mut close_citool = false;
            if success {
                match completion {
                    Some(WorkerCompletion::Revert(undo)) => {
                        app.last_revert = Some(undo);
                    }
                    Some(WorkerCompletion::UndoRevert) => {
                        app.last_revert = None;
                    }
                    Some(WorkerCompletion::Commit) => {
                        app.citool_committed = true;
                        set_text(app.commit_message, "");
                        unsafe { SendMessageW(app.amend_check, BM_SETCHECK, 0, 0) };
                        unsafe { update_commit_label(app) };
                        close_citool = app.citool;
                    }
                    Some(WorkerCompletion::ReapplyFonts) => unsafe {
                        apply_app_fonts(app);
                    },
                    Some(WorkerCompletion::Output(output)) => {
                        let text = wide(&output);
                        let caption = wide("Database Operation");
                        unsafe {
                            MessageBoxW(
                                GetParent(app.staged_list),
                                text.as_ptr(),
                                caption.as_ptr(),
                                0x0040,
                            )
                        };
                    }
                    None => {}
                }
            }
            if success && should_refresh {
                unsafe { refresh(app) };
            }
            if let Some(preview) = preview {
                unsafe { set_diff_text(app.diff_view, &preview) };
            }
            if !close_citool {
                if !message.is_empty() {
                    set_text(app.status_text, &message);
                }
            } else {
                unsafe { DestroyWindow(GetParent(app.staged_list)) };
            }
        }
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => {
            app.worker = None;
            app.worker_token = None;
            app.worker_cancellable = false;
            set_text(app.status_text, "Git operation worker disconnected.");
            unsafe { update_actions(app) };
        }
    }
}

unsafe fn stage_all(app: &mut App) {
    unsafe { start_local_mutation(app, LocalMutation::StageAll) };
}

unsafe fn unstage_all(app: &mut App) {
    unsafe { start_local_mutation(app, LocalMutation::UnstageAll) };
}

unsafe fn start_local_mutation(app: &mut App, mutation: LocalMutation) {
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A background Git operation is already running.",
        );
        return;
    }
    let status = match &mutation {
        LocalMutation::Stage(path) => format!("Staging '{}'...", path.display()),
        LocalMutation::Unstage(path) => format!("Unstaging '{}'...", path.display()),
        LocalMutation::StageAll => "Staging all changes...".to_owned(),
        LocalMutation::UnstageAll => "Unstaging all changes...".to_owned(),
        LocalMutation::StageHunk { unstage, .. } | LocalMutation::StageLines { unstage, .. } => {
            if *unstage {
                "Unstaging selected diff...".to_owned()
            } else {
                "Staging selected diff...".to_owned()
            }
        }
        LocalMutation::RevertHunk { .. } => "Reverting hunk...".to_owned(),
        LocalMutation::RevertLines { .. } => "Reverting selected lines...".to_owned(),
        LocalMutation::UndoRevert(_) => "Undoing last revert...".to_owned(),
        LocalMutation::Discard(path) => {
            format!("Discarding changes to '{}'...", path.display())
        }
        LocalMutation::Commit { amend, .. } => {
            if *amend {
                "Amending commit...".to_owned()
            } else {
                "Committing...".to_owned()
            }
        }
        LocalMutation::DeleteTag(tag) => format!("Deleting local tag '{tag}'..."),
        LocalMutation::AddRemote { name, .. } => format!("Adding remote '{name}'..."),
        LocalMutation::RemoveRemote(remote) => format!("Removing remote '{remote}'..."),
        LocalMutation::AddGuiTool { tool, global } => format!(
            "Adding {} tool '{}'...",
            if *global { "global" } else { "repository" },
            tool.name
        ),
        LocalMutation::RemoveGuiTool(tool) => format!("Removing GUI tool '{tool}'..."),
        LocalMutation::AbortMerge => "Aborting merge...".to_owned(),
        LocalMutation::SaveOptions { global, .. } => {
            if *global {
                "Saving global Options...".to_owned()
            } else {
                "Saving repository Options...".to_owned()
            }
        }
        LocalMutation::RenameBranch { old, .. } => format!("Renaming branch '{old}'..."),
        LocalMutation::ResetHard => "Resetting all uncommitted changes...".to_owned(),
        LocalMutation::DatabaseStatistics => "Reading database statistics...".to_owned(),
        LocalMutation::DatabaseCompress => "Compressing object database...".to_owned(),
        LocalMutation::DatabaseVerify => "Verifying object database...".to_owned(),
    };
    let root = app.repository.root().to_path_buf();
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.staged_list) as usize };
    thread::spawn(move || {
        let result = (|| {
            let repository = Repository::open(root)?;
            let mut completion = None;
            let message = match mutation {
                LocalMutation::Stage(path) => {
                    repository.stage(&path)?;
                    format!("Staged '{}'.", path.display())
                }
                LocalMutation::Unstage(path) => {
                    repository.unstage(&path)?;
                    format!("Unstaged '{}'.", path.display())
                }
                LocalMutation::StageAll => {
                    repository.stage_all()?;
                    "Staged all changes.".to_owned()
                }
                LocalMutation::UnstageAll => {
                    repository.unstage_all()?;
                    "Unstaged all changes.".to_owned()
                }
                LocalMutation::StageHunk {
                    path,
                    hunk_index,
                    unstage,
                    options,
                } => {
                    repository.apply_diff_hunk_with_options(&path, hunk_index, unstage, options)?;
                    if unstage {
                        "Hunk unstaged.".to_owned()
                    } else {
                        "Hunk staged.".to_owned()
                    }
                }
                LocalMutation::StageLines {
                    path,
                    changes,
                    unstage,
                    options,
                } => {
                    repository.apply_diff_lines_with_options(&path, &changes, unstage, options)?;
                    format!(
                        "{} selected line{} {}.",
                        changes.len(),
                        if changes.len() == 1 { "" } else { "s" },
                        if unstage { "unstaged" } else { "staged" }
                    )
                }
                LocalMutation::RevertHunk {
                    path,
                    hunk_index,
                    untracked,
                    options,
                } => {
                    let diff = if untracked {
                        repository.untracked_diff_with_options(&path, options)?
                    } else {
                        repository.diff_with_options(&path, false, options)?
                    };
                    let expected_patch = diff_hunk_patch(&diff, hunk_index)?;
                    let undo = repository.revert_diff_hunk_with_undo(
                        &path,
                        hunk_index,
                        &expected_patch,
                        options,
                    )?;
                    completion = Some(WorkerCompletion::Revert(undo));
                    "Hunk reverted. Undo is available.".to_owned()
                }
                LocalMutation::RevertLines {
                    path,
                    changes,
                    options,
                } => {
                    let undo = repository.revert_diff_lines_with_undo(&path, &changes, options)?;
                    completion = Some(WorkerCompletion::Revert(undo));
                    "Selected lines reverted. Undo is available.".to_owned()
                }
                LocalMutation::UndoRevert(undo) => {
                    repository.undo_revert(&undo)?;
                    completion = Some(WorkerCompletion::UndoRevert);
                    "Undid the last revert.".to_owned()
                }
                LocalMutation::Discard(path) => {
                    repository.discard_worktree(&path)?;
                    format!("Discarded unstaged changes to '{}'.", path.display())
                }
                LocalMutation::Commit { message, amend } => {
                    let subject = message.trim().lines().next().unwrap_or("commit").to_owned();
                    repository.commit(&message, amend)?;
                    let cleanup_error = repository
                        .save_commit_draft_backup("")
                        .err()
                        .map(|error| error.to_string());
                    completion = Some(WorkerCompletion::Commit);
                    let mut status =
                        format!("{}: {subject}", if amend { "Amended" } else { "Committed" });
                    if let Some(error) = cleanup_error {
                        status.push_str(&format!(", but draft cleanup failed: {error}"));
                    }
                    status
                }
                LocalMutation::DeleteTag(tag) => {
                    repository.delete_tag(&tag)?;
                    format!("Deleted local tag '{tag}'.")
                }
                LocalMutation::AddRemote { name, url } => {
                    repository.add_remote(&name, &url)?;
                    format!("Added remote '{name}'.")
                }
                LocalMutation::RemoveRemote(remote) => {
                    repository.remove_remote(&remote)?;
                    format!("Removed remote '{remote}'.")
                }
                LocalMutation::AddGuiTool { tool, global } => {
                    repository.add_gui_tool(&tool, global)?;
                    format!(
                        "Added {} Git GUI tool '{}'.",
                        if global { "global" } else { "repository" },
                        tool.name
                    )
                }
                LocalMutation::RemoveGuiTool(tool) => {
                    repository.remove_gui_tool(&tool)?;
                    format!("Removed Git GUI tool '{tool}'.")
                }
                LocalMutation::AbortMerge => {
                    repository.abort_merge()?;
                    "Merge aborted.".to_owned()
                }
                LocalMutation::SaveOptions {
                    options,
                    global,
                    fonts,
                } => {
                    if global {
                        repository.save_global_gui_behavior_options(&options)?;
                    } else {
                        repository.save_gui_behavior_options(&options)?;
                    }
                    if let Some((ui, diff)) = fonts {
                        repository.save_gui_fonts(&ui, &diff)?;
                        completion = Some(WorkerCompletion::ReapplyFonts);
                    }
                    if global {
                        "Global Options saved; repository overrides still take precedence."
                            .to_owned()
                    } else {
                        "Repository Options saved.".to_owned()
                    }
                }
                LocalMutation::RenameBranch { old, new } => {
                    repository.rename_branch(&old, &new)?;
                    format!("Renamed branch '{old}' to '{new}'.")
                }
                LocalMutation::ResetHard => {
                    repository.reset_hard()?;
                    "Reset completed.".to_owned()
                }
                LocalMutation::DatabaseStatistics => {
                    let output = repository.count_objects()?;
                    completion = Some(WorkerCompletion::Output(output));
                    "Database statistics complete.".to_owned()
                }
                LocalMutation::DatabaseCompress => {
                    let output = repository.compress_database()?;
                    completion = Some(WorkerCompletion::Output(output));
                    "Database compression complete.".to_owned()
                }
                LocalMutation::DatabaseVerify => {
                    let output = repository.verify_database()?;
                    completion = Some(WorkerCompletion::Output(if output.trim().is_empty() {
                        "Database verification completed without findings.".to_owned()
                    } else {
                        output
                    }));
                    "Database verification complete.".to_owned()
                }
            };
            Ok((message, completion))
        })();
        let (result, completion) = match result {
            Ok((message, completion)) => (Ok(message), completion),
            Err(error) => (Err(error), None),
        };
        let _ = sender.send(WorkerResult {
            result,
            refresh: true,
            preview: None,
            completion,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
    app.worker = Some(receiver);
    app.worker_token = None;
    app.worker_cancellable = false;
    set_text(app.status_text, &status);
    unsafe { update_actions(app) };
}

unsafe fn start_local_branch_operation(app: &mut App, operation: LocalBranchOperation) {
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A background Git operation is already running.",
        );
        return;
    }
    let status = match &operation {
        LocalBranchOperation::SwitchLocal(branch) => format!("Switching to '{branch}'..."),
        LocalBranchOperation::CheckoutTracking(branch) => {
            format!("Checking out tracking branch '{branch}'...")
        }
        LocalBranchOperation::CheckoutDetached(revision) => {
            format!("Checking out '{revision}' in detached HEAD...")
        }
        LocalBranchOperation::Merge(branch) => format!("Merging '{branch}'..."),
        LocalBranchOperation::Create(branch) => format!("Creating '{branch}'..."),
        LocalBranchOperation::Delete(branch) => format!("Deleting '{branch}'..."),
    };
    let root = app.repository.root().to_path_buf();
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.staged_list) } as usize;
    thread::spawn(move || {
        let result = (|| {
            let repository = Repository::open(root)?;
            match operation {
                LocalBranchOperation::SwitchLocal(branch) => {
                    repository.switch_branch(&branch)?;
                    Ok(format!("Switched to '{branch}'."))
                }
                LocalBranchOperation::CheckoutTracking(branch) => {
                    repository.checkout_remote_tracking_branch(&branch)?;
                    Ok(format!("Checked out '{branch}' in detached HEAD."))
                }
                LocalBranchOperation::CheckoutDetached(revision) => {
                    repository.checkout_revision_detached(&revision)?;
                    Ok(format!("Checked out '{revision}' in detached HEAD."))
                }
                LocalBranchOperation::Merge(branch) => match repository.merge_branch(&branch)? {
                    MergeResult::Merged => Ok(format!("Merged '{branch}'.")),
                    MergeResult::Conflicts => {
                        Ok("Merge conflicts: resolve, commit, or Abort Merge.".to_owned())
                    }
                },
                LocalBranchOperation::Create(branch) => {
                    repository.create_and_switch_branch(&branch)?;
                    Ok(format!("Created and switched to '{branch}'."))
                }
                LocalBranchOperation::Delete(branch) => {
                    repository.delete_branch(&branch)?;
                    Ok(format!("Deleted local branch '{branch}'."))
                }
            }
        })();
        let _ = sender.send(WorkerResult {
            result,
            refresh: true,
            preview: None,
            completion: None,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
    app.worker = Some(receiver);
    app.worker_token = None;
    app.worker_cancellable = false;
    set_text(app.status_text, &status);
    unsafe { update_actions(app) };
}

unsafe fn switch_branch(app: &mut App) {
    let selected = unsafe { SendMessageW(app.branch_list, CB_GETCURSEL, 0, 0) };
    let Some((branch, local)) = selected_branch(app, selected) else {
        set_text(
            app.status_text,
            "Select a local or remote-tracking branch first.",
        );
        return;
    };

    let operation = if local {
        LocalBranchOperation::SwitchLocal(branch)
    } else {
        LocalBranchOperation::CheckoutTracking(branch)
    };
    unsafe { start_local_branch_operation(app, operation) };
}

unsafe fn show_checkout_revision(app: &mut App) {
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A background Git operation is already running.",
        );
        return;
    }
    let choices = checkout_revision_choices(&app.branches, &app.remote_branches, &app.tags);
    let parent = unsafe { GetParent(app.branch_list) };
    let value = match unsafe { checkout_prompt(parent, choices) } {
        Ok(Some(value)) => value,
        Ok(None) => return,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let operation = match value {
        (RevisionKind::Local, branch) => LocalBranchOperation::SwitchLocal(branch),
        (RevisionKind::Tracking, branch) => LocalBranchOperation::CheckoutTracking(branch),
        (RevisionKind::Tag, revision) | (RevisionKind::Expression, revision) => {
            LocalBranchOperation::CheckoutDetached(revision)
        }
    };
    unsafe { start_local_branch_operation(app, operation) };
}

fn checkout_revision_choices(
    local: &[String],
    tracking: &[String],
    tags: &[String],
) -> Vec<RevisionChoice> {
    let mut choices = local
        .iter()
        .map(|branch| RevisionChoice {
            kind: RevisionKind::Local,
            label: branch.clone(),
            reference: branch.clone(),
        })
        .collect::<Vec<_>>();
    choices.extend(tracking.iter().map(|reference| {
        RevisionChoice {
            kind: RevisionKind::Tracking,
            label: reference
                .strip_prefix("refs/remotes/")
                .unwrap_or(reference)
                .to_owned(),
            reference: reference.clone(),
        }
    }));
    choices.extend(tags.iter().map(|tag| RevisionChoice {
        kind: RevisionKind::Tag,
        label: tag.clone(),
        reference: format!("refs/tags/{tag}"),
    }));
    choices
}

unsafe fn merge_branch(app: &mut App) {
    let selected = unsafe { SendMessageW(app.branch_list, CB_GETCURSEL, 0, 0) };
    let Some((branch, _local)) = selected_branch(app, selected) else {
        set_text(
            app.status_text,
            "Select a local or remote-tracking branch first.",
        );
        return;
    };

    unsafe { start_local_branch_operation(app, LocalBranchOperation::Merge(branch)) };
}

unsafe fn create_branch(app: &mut App) {
    let length = unsafe { GetWindowTextLengthW(app.branch_name) };
    if length <= 0 {
        let parent = unsafe { GetParent(app.branch_list) };
        let name = match unsafe {
            named_value_prompt(parent, Vec::new(), "Create Branch", "Branch name", "Create")
        } {
            Ok(Some((_, name))) => name,
            Ok(None) => return,
            Err(error) => {
                set_text(app.status_text, &error.to_string());
                return;
            }
        };
        let name = name.trim().to_owned();
        if name.is_empty() {
            set_text(app.status_text, "Enter a branch name.");
            return;
        }
        unsafe { start_local_branch_operation(app, LocalBranchOperation::Create(name)) };
        return;
    }

    let mut buffer = vec![0u16; length as usize + 1];
    let copied =
        unsafe { GetWindowTextW(app.branch_name, buffer.as_mut_ptr(), buffer.len() as i32) };
    let name = String::from_utf16_lossy(&buffer[..copied.max(0) as usize]);
    unsafe { start_local_branch_operation(app, LocalBranchOperation::Create(name)) };
}

unsafe fn delete_branch(app: &mut App) {
    let selected = unsafe { SendMessageW(app.branch_list, CB_GETCURSEL, 0, 0) };
    let Some(branch) = usize::try_from(selected)
        .ok()
        .and_then(|index| app.branches.get(index))
        .cloned()
    else {
        set_text(app.status_text, "Select a local branch first.");
        return;
    };

    let prompt = wide(&format!(
        "Delete local branch '{branch}'? Git will refuse if it has unmerged commits."
    ));
    let caption = wide("Confirm Branch Deletion");
    let parent = unsafe { GetParent(app.branch_list) };
    let answer = unsafe {
        MessageBoxW(
            parent,
            prompt.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if answer != IDYES {
        return;
    }

    unsafe { start_local_branch_operation(app, LocalBranchOperation::Delete(branch)) };
}

unsafe fn rename_branch(app: &mut App) {
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A background Git operation is already running.",
        );
        return;
    }
    let parent = unsafe { GetParent(app.branch_list) };
    let template = app.repository.new_branch_template().unwrap_or_default();
    let values = match unsafe {
        rename_branch_prompt(parent, app.branches.clone(), &app.current_head, template)
    } {
        Ok(Some(values)) => values,
        Ok(None) => return,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    unsafe {
        start_local_mutation(
            app,
            LocalMutation::RenameBranch {
                old: values.0,
                new: values.1,
            },
        )
    };
}

unsafe fn reset_branch(app: &mut App) {
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A background Git operation is already running.",
        );
        return;
    }
    let prompt = if app.merge_in_progress {
        "Abort merge? This discards ALL uncommitted changes."
    } else {
        "Reset changes? This discards ALL uncommitted changes."
    };
    let text = wide(prompt);
    let caption = wide(if app.merge_in_progress {
        "Abort Merge"
    } else {
        "Reset Changes"
    });
    let parent = unsafe { GetParent(app.staged_list) };
    let answer = unsafe {
        MessageBoxW(
            parent,
            text.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if answer == IDYES {
        unsafe { start_local_mutation(app, LocalMutation::ResetHard) };
    }
}

fn selected_branch(app: &App, selected: isize) -> Option<(String, bool)> {
    let index = usize::try_from(selected).ok()?;
    selected_branch_choice(&app.branches, &app.remote_branches, index)
}

fn selected_branch_choice(
    local: &[String],
    remote: &[String],
    index: usize,
) -> Option<(String, bool)> {
    local
        .get(index)
        .cloned()
        .map(|branch| (branch, true))
        .or_else(|| {
            remote
                .get(index.checked_sub(local.len())?)
                .cloned()
                .map(|branch| (branch, false))
        })
}

unsafe fn abort_merge(app: &mut App) {
    let prompt = wide(&format!(
        "Abort the merge on '{}'? This discards conflict-resolution work.",
        app.current_head
    ));
    let caption = wide("Confirm Abort Merge");
    let parent = unsafe { GetParent(app.staged_list) };
    let answer = unsafe {
        MessageBoxW(
            parent,
            prompt.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if answer != IDYES {
        return;
    }

    unsafe { start_local_mutation(app, LocalMutation::AbortMerge) };
}

unsafe fn refresh(app: &mut App) {
    unsafe { refresh_state(app, true) };
}

unsafe fn refresh_state(app: &mut App, include_history: bool) {
    if app.refresh_receiver.is_some() {
        app.refresh_generation = app.refresh_generation.wrapping_add(1);
    }
    let generation = app.refresh_generation.wrapping_add(1);
    app.refresh_generation = generation;
    let repository = app.repository.clone();
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.staged_list) as usize };
    thread::spawn(move || {
        let result = (|| {
            let snapshot = repository.snapshot_for_gui()?;
            let branches = repository.branches()?;
            let remotes = repository.remotes()?;
            let remote_branches = repository.remote_tracking_branches()?;
            let commits = include_history
                .then(|| repository.recent_commits(30))
                .transpose()?;
            Ok(RefreshData {
                snapshot,
                branches,
                remotes,
                remote_branches,
                commits,
            })
        })();
        let _ = sender.send(RefreshResult {
            generation,
            include_history,
            result,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_REFRESH, generation as usize, 0) };
    });
    app.refresh_receiver = Some(receiver);
    set_text(app.status_text, "Scanning repository...");
    unsafe { update_actions(app) };
}

unsafe fn apply_refresh_state(app: &mut App, include_history: bool, data: RefreshData) {
    let (_, staged_label, unstaged_label) = main_window_labels();
    let previous_selection = app.selected_file.clone();
    let previous_diff_position = unsafe { diff_view_position(app.diff_view) };
    let RefreshData {
        snapshot,
        branches,
        remotes,
        remote_branches,
        commits,
    } = data;
    {
        let selected_remote = selected_remote(app);
        let head = snapshot.head;
        let statuses = snapshot.statuses;
        let merge_in_progress = snapshot.merge_in_progress;
        let merge_message = snapshot.merge_message;
        app.upstream = snapshot.upstream;
        app.branches = branches;
        app.remote_branches = remote_branches;
        app.current_head = head.clone();
        app.merge_in_progress = merge_in_progress;
        app.remotes = remotes;
        app.statuses = statuses;
        if merge_in_progress
            && let Some(message) = merge_message
            && unsafe { GetWindowTextLengthW(app.commit_message) } == 0
        {
            set_multiline_text(app.commit_message, &message);
        }
        app.staged_indices.clear();
        app.unstaged_indices.clear();
        app.selected_file = None;
        unsafe {
            SendMessageW(app.staged_list, LB_RESETCONTENT, 0, 0);
            SendMessageW(app.unstaged_list, LB_RESETCONTENT, 0, 0);
            SendMessageW(app.branch_list, CB_RESETCONTENT, 0, 0);
            SendMessageW(app.remote_list(), CB_RESETCONTENT, 0, 0);
            if include_history {
                SendMessageW(app.history_list, LB_RESETCONTENT, 0, 0);
            }
        }
        let mut selected_branch = None;
        for (index, branch) in app.branches.iter().enumerate() {
            let label = wide(branch);
            unsafe { SendMessageW(app.branch_list, CB_ADDSTRING, 0, label.as_ptr() as isize) };
            if branch == &head {
                selected_branch = Some(index);
            }
        }
        for branch in &app.remote_branches {
            let label = format!(
                "[tracking] {}",
                branch.strip_prefix("refs/remotes/").unwrap_or(branch)
            );
            let label = wide(&label);
            unsafe { SendMessageW(app.branch_list, CB_ADDSTRING, 0, label.as_ptr() as isize) };
        }
        if let Some(index) = selected_branch {
            unsafe { SendMessageW(app.branch_list, CB_SETCURSEL, index, 0) };
        }
        let mut selected_remote_index = None;
        for (index, remote) in app.remotes.iter().enumerate() {
            let label = wide(remote);
            unsafe { SendMessageW(app.remote_list(), CB_ADDSTRING, 0, label.as_ptr() as isize) };
            if selected_remote.as_deref() == Some(remote.as_str()) {
                selected_remote_index = Some(index);
            }
        }
        let remote_index = selected_remote_index.or_else(|| (!app.remotes.is_empty()).then_some(0));
        if let Some(index) = remote_index {
            unsafe { SendMessageW(app.remote_list(), CB_SETCURSEL, index, 0) };
        }
        let options_error = match app.repository.gui_behavior_options() {
            Ok(options) => {
                app.diff_options = DiffOptions {
                    context_lines: options.diff_context_lines,
                    whole_file: options.diff_whole_file,
                    ignore_whitespace: false,
                };
                unsafe {
                    SendMessageW(
                        control_by_id(app, ID_PRUNE),
                        BM_SETCHECK,
                        usize::from(options.prune_during_fetch),
                        0,
                    );
                }
                None
            }
            Err(error) => Some(error.to_string()),
        };
        if options_error.is_some() {
            unsafe {
                SendMessageW(control_by_id(app, ID_PRUNE), BM_SETCHECK, 0, 0);
            }
        }
        let tag_error = unsafe { refresh_tags(app) };
        let tool_error = unsafe { refresh_tools(app) };
        for (index, status) in app.statuses.iter().enumerate() {
            if status.is_staged() {
                app.staged_indices.push(index);
                let label = wide(&format!(
                    "{} {}  {}",
                    file_status_glyph(status, true),
                    status.index_status,
                    status.path.display()
                ));
                unsafe { SendMessageW(app.staged_list, LB_ADDSTRING, 0, label.as_ptr() as isize) };
            }
            if status.is_unstaged() {
                app.unstaged_indices.push(index);
                let label = wide(&format!(
                    "{} {}  {}",
                    file_status_glyph(status, false),
                    if status.index_status == '?' {
                        '?'
                    } else {
                        status.worktree_status
                    },
                    status.path.display()
                ));
                unsafe {
                    SendMessageW(app.unstaged_list, LB_ADDSTRING, 0, label.as_ptr() as isize)
                };
            }
        }
        set_text(app.staged_label, staged_label);
        set_text(app.unstaged_label, unstaged_label);
        if include_history {
            app.commits = commits.unwrap_or_default();
            unsafe { SendMessageW(app.history_list, LB_RESETCONTENT, 0, 0) };
            for commit in &app.commits {
                let label = wide(&format!(
                    "{} {} {} ({})",
                    commit.short_hash, commit.date, commit.subject, commit.author
                ));
                unsafe { SendMessageW(app.history_list, LB_ADDSTRING, 0, label.as_ptr() as isize) };
            }
            set_text(
                app.history_label,
                &format!("Recent Commits ({})", app.commits.len()),
            );
        }
        if let Some(error) = tag_error.or(tool_error).or(options_error) {
            set_text(app.status_text, &error);
        } else {
            let upstream = app.upstream.as_ref().map_or_else(
                || "no upstream".to_owned(),
                |upstream| {
                    if upstream.gone {
                        format!("{} (gone)", upstream.name)
                    } else if upstream.ahead == 0 && upstream.behind == 0 {
                        format!("{} (up to date)", upstream.name)
                    } else {
                        format!(
                            "{} (+{} / -{})",
                            upstream.name, upstream.ahead, upstream.behind
                        )
                    }
                },
            );
            set_text(
                app.status_text,
                &format!(
                    "{head} | {upstream} | {} staged, {} unstaged | {} tags",
                    app.staged_indices.len(),
                    app.unstaged_indices.len(),
                    app.tags.len()
                ),
            );
        }
        unsafe { update_actions(app) };
        if app.statuses.is_empty() {
            set_text(app.diff_view, "Working tree is clean.");
        } else {
            set_text(
                app.diff_view,
                "Select a staged or unstaged file to view its diff.",
            );
        }
        if let Some(previous) = previous_selection {
            let (list, indices) = if previous.staged {
                (app.staged_list, &app.staged_indices)
            } else {
                (app.unstaged_list, &app.unstaged_indices)
            };
            if let Some(row) = indices.iter().position(|index| {
                app.statuses
                    .get(*index)
                    .is_some_and(|status| status.path == previous.path)
            }) {
                unsafe {
                    SendMessageW(list, LB_SETCURSEL, row, 0);
                }
                app.selected_file = Some(previous);
                unsafe { show_selected_diff(app) };
                if let Some(position) = previous_diff_position {
                    unsafe { restore_diff_view_position(app.diff_view, position) };
                }
                unsafe { update_actions(app) };
            }
        }
    }
}
unsafe fn handle_refresh_result(app: &mut App) {
    let Some(receiver) = app.refresh_receiver.as_ref() else {
        return;
    };
    match receiver.try_recv() {
        Ok(result) => {
            if result.generation != app.refresh_generation {
                app.refresh_receiver = None;
                return;
            }
            app.refresh_receiver = None;
            match result.result {
                Ok(data) => unsafe { apply_refresh_state(app, result.include_history, data) },
                Err(error) => unsafe { apply_refresh_error(app, error) },
            }
            unsafe { update_actions(app) };
        }
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => {
            app.refresh_receiver = None;
            set_text(app.status_text, "Repository refresh worker disconnected.");
            unsafe { update_actions(app) };
        }
    }
}

unsafe fn apply_refresh_error(app: &mut App, error: io::Error) {
    app.statuses.clear();
    app.branches.clear();
    app.remote_branches.clear();
    app.current_head.clear();
    app.merge_in_progress = false;
    app.upstream = None;
    app.remotes.clear();
    app.tags.clear();
    app.gui_tools.clear();
    app.staged_indices.clear();
    app.unstaged_indices.clear();
    app.selected_file = None;
    unsafe {
        SendMessageW(app.staged_list, LB_RESETCONTENT, 0, 0);
        SendMessageW(app.unstaged_list, LB_RESETCONTENT, 0, 0);
        SendMessageW(app.branch_list, CB_RESETCONTENT, 0, 0);
        SendMessageW(app.remote_list(), CB_RESETCONTENT, 0, 0);
        SendMessageW(app.tag_list(), CB_RESETCONTENT, 0, 0);
        SendMessageW(tool_list(app), CB_RESETCONTENT, 0, 0);
        SendMessageW(app.history_list, LB_RESETCONTENT, 0, 0);
        update_actions(app);
    }
    app.commits.clear();
    set_text(app.history_label, "Recent Commits");
    set_text(app.diff_view, "Unable to load repository state.");
    set_text(app.status_text, &error.to_string());
}

fn observe_window_focus(app: &mut App, focused: bool) -> bool {
    let regained = window_focus_regained(app.window_was_focused, app.window_focused, focused);
    app.window_focused = Some(focused);
    app.window_was_focused |= focused;
    regained
}

fn window_focus_regained(was_focused: bool, previous: Option<bool>, focused: bool) -> bool {
    was_focused && previous == Some(false) && focused
}

unsafe fn refresh_tags(app: &mut App) -> Option<String> {
    let selected = selected_tag(app);
    unsafe { SendMessageW(app.tag_list(), CB_RESETCONTENT, 0, 0) };
    match app.repository.tags() {
        Ok(tags) => {
            app.tags = tags;
            let mut selected_index = None;
            for (index, tag) in app.tags.iter().enumerate() {
                let label = wide(tag);
                unsafe { SendMessageW(app.tag_list(), CB_ADDSTRING, 0, label.as_ptr() as isize) };
                if selected.as_deref() == Some(tag) {
                    selected_index = Some(index);
                }
            }
            if let Some(index) = selected_index {
                unsafe { SendMessageW(app.tag_list(), CB_SETCURSEL, index, 0) };
            }
            None
        }
        Err(error) => {
            app.tags.clear();
            Some(error.to_string())
        }
    }
}

unsafe fn refresh_tools(app: &mut App) -> Option<String> {
    let selected = selected_tool(app).map(|tool| tool.name);
    unsafe { SendMessageW(tool_list(app), CB_RESETCONTENT, 0, 0) };
    match app.repository.gui_tools() {
        Ok(tools) => {
            // refresh_state loads app.branches just before refreshing tools.
            let base_branch = match app.repository.base_branch_among(&app.branches) {
                Ok(base) => base,
                Err(error) => return Some(error.to_string()),
            };
            app.gui_tools = tools
                .into_iter()
                .filter(|tool| {
                    (!tool.name.contains("@BASE@") && !tool.command.contains("@BASE@"))
                        || base_branch.is_some()
                })
                .collect();
            let mut selected_index = None;
            for (index, tool) in app.gui_tools.iter().enumerate() {
                let base = base_branch.as_deref().unwrap_or_default();
                let label = wide(
                    &tool
                        .title
                        .as_deref()
                        .unwrap_or(&tool.name)
                        .replace("@BASE@", base),
                );
                unsafe { SendMessageW(tool_list(app), CB_ADDSTRING, 0, label.as_ptr() as isize) };
                if selected.as_deref() == Some(&tool.name) {
                    selected_index = Some(index);
                }
            }
            if let Some(index) = selected_index.or_else(|| (!app.gui_tools.is_empty()).then_some(0))
            {
                unsafe { SendMessageW(tool_list(app), CB_SETCURSEL, index, 0) };
            }
            let scopes = app.repository.gui_tool_config_scopes().unwrap_or_default();
            unsafe { rebuild_tools_menu(app, &scopes, base_branch.as_deref()) };
            None
        }
        Err(error) => {
            app.gui_tools.clear();
            unsafe { rebuild_tools_menu(app, &[], None) };
            Some(error.to_string())
        }
    }
}

fn resolve_gui_tool(app: &App, command: &str) -> io::Result<String> {
    resolve_gui_tool_command(app.repository.base_branch()?, command)
}

fn resolve_gui_tool_command(base: Option<String>, command: &str) -> io::Result<String> {
    if !command.contains("@BASE@") {
        return Ok(command.to_owned());
    }
    base.map(|base| command.replace("@BASE@", &base))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "this tool requires @BASE@, but no configured base branch exists",
            )
        })
}

unsafe fn update_actions(app: &App) {
    let has_staged = !app.staged_indices.is_empty();
    let has_unstaged = !app.unstaged_indices.is_empty();
    let staged_selection = app
        .selected_file
        .as_ref()
        .is_some_and(|selection| selection.staged);
    let unstaged_selection = app
        .selected_file
        .as_ref()
        .is_some_and(|selection| !selection.staged);
    let selected_branch = selected_branch(app, unsafe {
        SendMessageW(app.branch_list, CB_GETCURSEL, 0, 0)
    });
    let branch_selection = selected_branch.is_some();
    let deletable_branch = selected_branch
        .as_ref()
        .is_some_and(|(branch, local)| *local && branch != &app.current_head);
    let merge_target = selected_branch
        .as_ref()
        .is_some_and(|(branch, local)| !*local || branch != &app.current_head)
        && !app.merge_in_progress;
    let amend_available = !app.commits.is_empty();
    let amend_selected = amend_available
        && unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;
    let worker_running = app.worker.is_some() || app.refresh_receiver.is_some();
    let progress = unsafe { control_by_id(app, ID_BUSY_PROGRESS) };
    if !progress.is_null() {
        unsafe {
            ShowWindow(progress, if worker_running { SW_SHOW } else { 0 });
            SendMessageW(progress, 0x040a, usize::from(worker_running), 0);
        }
    }
    let remote_selected = selected_remote(app).is_some();
    let file_selection = app.selected_file.is_some();
    let unmerged_selection = unsafe { selected_unmerged_path(app) }.is_some();
    let partial_revert_available = unstaged_selection;
    let tag_selected = selected_tag(app).is_some();
    let tool = selected_tool(app);
    let tool_runnable = tool
        .as_ref()
        .is_some_and(|tool| !tool.needs_file || app.selected_file.is_some());
    let pull_available = app.upstream.as_ref().is_some_and(|upstream| !upstream.gone);

    for (id, enabled) in [
        (
            ID_STAGE,
            unstaged_selection && !unmerged_selection && !worker_running,
        ),
        (ID_UNSTAGE, staged_selection && !worker_running),
        (ID_STAGE_ALL, has_unstaged && !worker_running),
        (ID_UNSTAGE_ALL, has_staged && !worker_running),
        (
            ID_DISCARD,
            unstaged_selection && !unmerged_selection && !worker_running,
        ),
        (ID_COMMIT, (has_staged || amend_selected) && !worker_running),
        (ID_AMEND_CHECK, amend_available && !worker_running),
        (
            ID_SWITCH_BRANCH,
            branch_selection && !app.merge_in_progress && !worker_running,
        ),
        (ID_CREATE_BRANCH, !app.merge_in_progress && !worker_running),
        (
            ID_DELETE_BRANCH,
            deletable_branch && !app.merge_in_progress && !worker_running,
        ),
        (ID_MERGE_BRANCH, merge_target && !worker_running),
        (ID_ABORT_MERGE, app.merge_in_progress && !worker_running),
        (ID_FETCH, remote_selected && !worker_running),
        (
            ID_PULL,
            pull_available && !worker_running && !app.merge_in_progress,
        ),
        (ID_PUSH_DIALOG, !worker_running && !app.merge_in_progress),
        (ID_SET_UPSTREAM, !worker_running),
        (ID_PRUNE, remote_selected && !worker_running),
        (ID_FORCE_WITH_LEASE, !worker_running),
        (
            ID_CANCEL_OPERATION,
            worker_running && app.worker_cancellable,
        ),
        (ID_EXPLORE, true),
        (ID_GIT_BASH, true),
        (ID_VISUALIZE_CURRENT, !app.current_head.is_empty()),
        (ID_VISUALIZE_ALL, true),
        (ID_OPTIONS, !worker_running),
        (
            ID_BROWSE_FILES,
            !worker_running && !app.current_head.is_empty(),
        ),
        (
            ID_STAGE_HUNK,
            file_selection && !unmerged_selection && !worker_running,
        ),
        (
            ID_STAGE_LINE,
            file_selection && !unmerged_selection && !worker_running,
        ),
        (
            ID_REVERT_HUNK,
            partial_revert_available && !unmerged_selection && !worker_running,
        ),
        (
            ID_REVERT_LINE,
            partial_revert_available && !unmerged_selection && !worker_running,
        ),
        (ID_UNDO_REVERT, app.last_revert.is_some() && !worker_running),
        (ID_TAG_LIST, !worker_running),
        (ID_TAG_NAME, !worker_running),
        (
            ID_CREATE_TAG,
            !worker_running && !app.current_head.is_empty(),
        ),
        (ID_DELETE_TAG, tag_selected && !worker_running),
        (
            ID_PUSH_TAG,
            tag_selected && remote_selected && !worker_running,
        ),
        (
            ID_DELETE_REMOTE_TAG,
            tag_selected && remote_selected && !worker_running,
        ),
        (ID_TOOL_LIST, !worker_running),
        (ID_RUN_TOOL, tool_runnable && !worker_running),
        (ID_ADD_TOOL, !worker_running),
        (ID_REMOVE_TOOL, tool.is_some() && !worker_running),
        (ID_BLAME, file_selection && !worker_running),
        (ID_DIFF_NEXT, file_selection && !worker_running),
        (ID_DIFF_PREVIOUS, file_selection && !worker_running),
        (ID_USE_OURS, unmerged_selection && !worker_running),
        (ID_USE_THEIRS, unmerged_selection && !worker_running),
        (ID_MARK_RESOLVED, unmerged_selection && !worker_running),
        (ID_SHOW_BASE, unmerged_selection && !worker_running),
        (ID_MERGE_TOOL, unmerged_selection && !worker_running),
        (ID_REMOVE_REMOTE, remote_selected && !worker_running),
        (ID_ADD_REMOTE, !worker_running),
        (ID_DELETE_REMOTE_BRANCH, remote_selected && !worker_running),
    ] {
        unsafe { EnableWindow(control_by_id(app, id), i32::from(enabled)) };
    }
    set_text(
        unsafe { control_by_id(app, ID_STAGE_HUNK) },
        if staged_selection {
            "Unstage Hunk"
        } else {
            "Stage Hunk"
        },
    );
    set_text(
        unsafe { control_by_id(app, ID_STAGE_LINE) },
        if staged_selection {
            "Unstage Lines"
        } else {
            "Stage Lines"
        },
    );
    unsafe { update_conflict_controls(app) };
}

impl App {
    fn remote_list(&self) -> Handle {
        unsafe { control_by_id(self, ID_REMOTE_LIST) }
    }

    fn tag_list(&self) -> Handle {
        unsafe { control_by_id(self, ID_TAG_LIST) }
    }
}

unsafe fn select_file(app: &mut App, staged: bool) {
    let (list, indices) = if staged {
        (app.staged_list, &app.staged_indices)
    } else {
        (app.unstaged_list, &app.unstaged_indices)
    };
    let selected = unsafe { SendMessageW(list, LB_GETCURSEL, 0, 0) };
    let selection = if selected < 0 {
        None
    } else {
        indices
            .get(selected as usize)
            .and_then(|index| app.statuses.get(*index))
            .map(|status| DiffSelection {
                path: status.path.clone(),
                index_status: status.index_status,
                staged,
            })
    };
    app.selected_file = selection;
    unsafe { update_actions(app) };
    unsafe { show_selected_diff(app) };
}

unsafe fn select_commit(app: &mut App) {
    let selected = unsafe { SendMessageW(app.history_list, LB_GETCURSEL, 0, 0) };
    let Some(commit) = usize::try_from(selected)
        .ok()
        .and_then(|index| app.commits.get(index))
        .map(|commit| {
            (
                commit.hash.clone(),
                commit.short_hash.clone(),
                commit.subject.clone(),
                commit.author.clone(),
                commit.date.clone(),
            )
        })
    else {
        set_text(app.diff_view, "Select a commit to view its patch.");
        return;
    };

    app.selected_file = None;
    unsafe { update_actions(app) };
    match app.repository.commit_diff(&commit.0) {
        Ok(diff) => {
            unsafe { set_diff_text(app.diff_view, &diff) };
            set_text(
                app.status_text,
                &format!("{}  {}  ({}, {})", commit.1, commit.2, commit.3, commit.4),
            );
        }
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn change_index(app: &mut App, stage: bool) {
    let Some(selection) = app.selected_file.as_ref() else {
        set_text(app.status_text, "Select a file first.");
        return;
    };
    if stage && selection.staged {
        set_text(app.status_text, "Select an unstaged file to stage it.");
        return;
    }
    if !stage && !selection.staged {
        set_text(app.status_text, "Select a staged file to unstage it.");
        return;
    }
    let mutation = if stage {
        LocalMutation::Stage(selection.path.clone())
    } else {
        LocalMutation::Unstage(selection.path.clone())
    };
    unsafe { start_local_mutation(app, mutation) };
}

unsafe fn selected_unmerged_path(app: &App) -> Option<&PathBuf> {
    if let Some(selection) = app.selected_file.as_ref()
        && app
            .statuses
            .iter()
            .any(|status| status.path == selection.path && status.is_unmerged())
    {
        return Some(&selection.path);
    }
    let mut conflicts = app.statuses.iter().filter(|status| status.is_unmerged());
    let path = &conflicts.next()?.path;
    conflicts.next().is_none().then_some(path)
}

unsafe fn resolve_selected_conflict(app: &mut App, side: ConflictSide) {
    let Some(path) = unsafe { selected_unmerged_path(app) }.cloned() else {
        set_text(app.status_text, "Select an unresolved file first.");
        return;
    };
    let side_name = if side == ConflictSide::Ours {
        "ours (current branch)"
    } else {
        "theirs (merged branch)"
    };
    let prompt = wide(&format!(
        "Replace '{}' with {side_name} and mark it resolved? This overwrites the working-tree resolution.",
        path.display()
    ));
    let caption = wide("Confirm Conflict Resolution");
    let parent = unsafe { GetParent(app.staged_list) };
    let answer = unsafe {
        MessageBoxW(
            parent,
            prompt.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if answer != IDYES {
        return;
    }
    let root = app.repository.root().to_path_buf();
    let message = format!("Resolved '{}' using {side_name}.", path.display());
    begin_conflict_worker(
        app,
        "Resolving conflict...",
        move || {
            Repository::open(root)?.resolve_conflict(&path, side)?;
            Ok((message, None))
        },
        true,
    );
}

unsafe fn mark_selected_resolved(app: &mut App) {
    let Some(path) = unsafe { selected_unmerged_path(app) }.cloned() else {
        set_text(app.status_text, "Select an unresolved file first.");
        return;
    };
    let root = app.repository.root().to_path_buf();
    let message = format!("Marked '{}' resolved.", path.display());
    begin_conflict_worker(
        app,
        "Checking conflict resolution...",
        move || {
            let repository = Repository::open(root)?;
            if repository.has_conflict_markers(&path)? {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Conflict markers remain; edit the file before Mark Resolved.",
                ));
            }
            repository.stage(&path)?;
            Ok((message, None))
        },
        true,
    );
}

unsafe fn show_conflict_base(app: &mut App) {
    let Some(path) = unsafe { selected_unmerged_path(app) }.cloned() else {
        set_text(app.status_text, "Select an unresolved file first.");
        return;
    };
    let root = app.repository.root().to_path_buf();
    begin_conflict_worker(
        app,
        "Loading conflict base...",
        move || {
            let repository = Repository::open(root)?;
            let preview = match repository.conflict_base_contents(&path)? {
                Some(bytes) if bytes.contains(&0) => {
                    format!("Base version is binary ({} bytes).", bytes.len())
                }
                Some(bytes) => String::from_utf8(bytes).map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "Base version is not UTF-8 ({} bytes).",
                            error.as_bytes().len()
                        ),
                    )
                })?,
                None => "This conflict has no base version.".to_owned(),
            };
            Ok(("Loaded conflict base.".to_owned(), Some(preview)))
        },
        false,
    );
}

unsafe fn run_selected_merge_tool(app: &mut App) {
    let Some(path) = unsafe { selected_unmerged_path(app) }.cloned() else {
        set_text(app.status_text, "Select an unresolved file first.");
        return;
    };
    let prompt = wide(&format!(
        "Open the configured GUI merge tool for '{}'? Git may stage its result.",
        path.display()
    ));
    let caption = wide("Confirm Merge Tool");
    let parent = unsafe { GetParent(app.staged_list) };
    let answer = unsafe {
        MessageBoxW(
            parent,
            prompt.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if answer != IDYES {
        return;
    }
    let root = app.repository.root().to_path_buf();
    begin_conflict_worker(
        app,
        "Running merge tool...",
        move || {
            Repository::open(root)?.run_merge_tool(&path)?;
            Ok((
                "Merge tool finished. Review both the file and index before committing.".to_owned(),
                None,
            ))
        },
        true,
    );
}

fn begin_conflict_worker(
    app: &mut App,
    status: &str,
    operation: impl FnOnce() -> io::Result<(String, Option<String>)> + Send + 'static,
    refresh: bool,
) {
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.staged_list) as usize };
    thread::spawn(move || {
        let (result, preview) = match operation() {
            Ok((message, preview)) => (Ok(message), preview),
            Err(error) => (Err(error), None),
        };
        let _ = sender.send(WorkerResult {
            result,
            refresh,
            preview,
            completion: None,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_WORKER, 0, 0) };
    });
    app.worker = Some(receiver);
    app.worker_token = None;
    app.worker_cancellable = false;
    set_text(app.status_text, status);
    unsafe { update_actions(app) };
}

unsafe fn change_index_hunk(app: &mut App) {
    let Some(selection) = app.selected_file.clone() else {
        set_text(app.status_text, "Select a file first.");
        return;
    };
    let Some(position) = (unsafe { selected_diff_position(app) }) else {
        set_text(app.status_text, "Select a hunk in the diff first.");
        return;
    };
    let hunk_index = match position.hunk_index {
        Some(index) => index,
        None => {
            set_text(app.status_text, "Place the caret inside a diff hunk.");
            return;
        }
    };
    unsafe {
        start_local_mutation(
            app,
            LocalMutation::StageHunk {
                path: selection.path,
                hunk_index,
                unstage: selection.staged,
                options: app.diff_options,
            },
        )
    };
}

unsafe fn change_index_line(app: &mut App) {
    let Some(selection) = app.selected_file.clone() else {
        set_text(app.status_text, "Select a file first.");
        return;
    };
    let Some(changes) = (unsafe { selected_diff_changes(app) }) else {
        set_text(app.status_text, "Place the caret on a + or - diff line.");
        return;
    };
    unsafe {
        start_local_mutation(
            app,
            LocalMutation::StageLines {
                path: selection.path,
                changes,
                unstage: selection.staged,
                options: app.diff_options,
            },
        )
    };
}

unsafe fn revert_hunk(app: &mut App) {
    let Some(selection) = app.selected_file.clone() else {
        set_text(app.status_text, "Select an unstaged file first.");
        return;
    };
    if selection.staged {
        set_text(app.status_text, "Only unstaged hunks can be reverted.");
        return;
    }
    let Some(hunk_index) =
        (unsafe { selected_diff_position(app) }).and_then(|position| position.hunk_index)
    else {
        set_text(app.status_text, "Place the caret inside a diff hunk.");
        return;
    };
    unsafe {
        start_local_mutation(
            app,
            LocalMutation::RevertHunk {
                path: selection.path,
                hunk_index,
                untracked: selection.index_status == '?',
                options: app.diff_options,
            },
        )
    };
}

unsafe fn revert_line(app: &mut App) {
    let Some(selection) = app.selected_file.clone() else {
        set_text(app.status_text, "Select an unstaged file first.");
        return;
    };
    if selection.staged {
        set_text(app.status_text, "Only unstaged lines can be reverted.");
        return;
    }
    let Some(changes) = (unsafe { selected_diff_changes(app) }) else {
        set_text(app.status_text, "Place the caret on a + or - diff line.");
        return;
    };
    unsafe {
        start_local_mutation(
            app,
            LocalMutation::RevertLines {
                path: selection.path,
                changes,
                options: app.diff_options,
            },
        )
    };
}

unsafe fn undo_revert(app: &mut App) {
    let Some(undo) = app.last_revert.as_ref() else {
        set_text(app.status_text, "No revert is available to undo.");
        return;
    };
    unsafe { start_local_mutation(app, LocalMutation::UndoRevert(undo.clone())) };
}

unsafe fn selected_diff_position(app: &App) -> Option<DiffPosition> {
    let mut start = 0u32;
    let mut end = 0u32;
    unsafe {
        SendMessageW(
            app.diff_view,
            EM_GETSEL,
            (&mut start as *mut u32) as usize,
            (&mut end as *mut u32) as isize,
        )
    };
    let _ = end;
    let text = get_text(app.diff_view);
    diff_position_at_utf16(&text, unsafe {
        rich_edit_position_to_crlf(app.diff_view, start as usize)
    })
}

unsafe fn selected_diff_changes(app: &App) -> Option<Vec<(usize, String)>> {
    let mut start = 0u32;
    let mut end = 0u32;
    unsafe {
        SendMessageW(
            app.diff_view,
            EM_GETSEL,
            (&mut start as *mut u32) as usize,
            (&mut end as *mut u32) as isize,
        )
    };
    diff_changes_in_utf16_range(
        &get_text(app.diff_view),
        unsafe { rich_edit_position_to_crlf(app.diff_view, start as usize) },
        unsafe { rich_edit_position_to_crlf(app.diff_view, end as usize) },
    )
}

unsafe fn rich_edit_position_to_crlf(control: Handle, position: usize) -> usize {
    const EM_LINEFROMCHAR: u32 = 0x00c9;
    let line = unsafe { SendMessageW(control, EM_LINEFROMCHAR, position, 0) }.max(0) as usize;
    position + line
}

unsafe fn navigate_diff_change(app: &App, next: bool) {
    const EM_LINEFROMCHAR: u32 = 0x00c9;
    const EM_LINEINDEX: u32 = 0x00bb;
    let text = get_text(app.diff_view);
    let mut caret = 0i32;
    unsafe { SendMessageW(app.diff_view, EM_GETSEL, &mut caret as *mut i32 as usize, 0) };
    let current_line = unsafe { SendMessageW(app.diff_view, EM_LINEFROMCHAR, caret as usize, 0) };
    let Some(target_line) = target_diff_hunk_line(&text, current_line, next) else {
        return;
    };
    let caret = unsafe { SendMessageW(app.diff_view, EM_LINEINDEX, target_line as usize, 0) };
    unsafe { SendMessageW(app.diff_view, EM_SETSEL, caret as usize, caret) };
}

fn target_diff_hunk_line(text: &str, current_line: isize, next: bool) -> Option<isize> {
    let hunks = text
        .split('\n')
        .enumerate()
        .filter_map(|(line, text)| text.starts_with("@@ ").then_some(line as isize))
        .collect::<Vec<_>>();
    if next {
        hunks
            .iter()
            .copied()
            .find(|line| *line > current_line)
            .or_else(|| hunks.first().copied())
    } else {
        hunks
            .iter()
            .copied()
            .rev()
            .find(|line| *line < current_line)
            .or_else(|| hunks.last().copied())
    }
}

#[derive(Debug, Eq, PartialEq)]
struct DiffPosition {
    hunk_index: Option<usize>,
    change: Option<(usize, String)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DiffLineStyle {
    Hunk,
    Addition,
    Removal,
}

fn diff_line_style(line: &str, in_hunk: bool) -> Option<DiffLineStyle> {
    if line.starts_with("@@ ") {
        Some(DiffLineStyle::Hunk)
    } else if in_hunk && line.starts_with('+') && !line.starts_with("+++ ") {
        Some(DiffLineStyle::Addition)
    } else if in_hunk && line.starts_with('-') && !line.starts_with("--- ") {
        Some(DiffLineStyle::Removal)
    } else {
        None
    }
}

fn diff_position_at_utf16(text: &str, caret: usize) -> Option<DiffPosition> {
    let mut offset = 0;
    let mut hunk_index = None;
    let mut hunk_count = 0;
    let mut change_count = 0;
    for raw_line in text.split_inclusive('\n') {
        let line_end = offset + raw_line.encode_utf16().count();
        let line = raw_line
            .strip_suffix('\n')
            .unwrap_or(raw_line)
            .strip_suffix('\r')
            .unwrap_or_else(|| raw_line.trim_end_matches('\n'));
        if line.starts_with("@@ ") {
            hunk_index = Some(hunk_count);
            hunk_count += 1;
        }
        let is_change = hunk_index.is_some()
            && ((line.starts_with('+') && !line.starts_with("+++ "))
                || (line.starts_with('-') && !line.starts_with("--- ")));
        if caret >= offset && caret < line_end {
            return Some(DiffPosition {
                hunk_index,
                change: is_change.then(|| (change_count, line.to_owned())),
            });
        }
        if is_change {
            change_count += 1;
        }
        offset = line_end;
    }
    if !text.is_empty() && caret == text.encode_utf16().count() {
        return Some(DiffPosition {
            hunk_index,
            change: None,
        });
    }
    None
}

fn diff_changes_in_utf16_range(
    text: &str,
    selection_start: usize,
    selection_end: usize,
) -> Option<Vec<(usize, String)>> {
    let (selection_start, selection_end) = if selection_start <= selection_end {
        (selection_start, selection_end)
    } else {
        (selection_end, selection_start)
    };
    let mut offset = 0;
    let mut in_hunk = false;
    let mut change_count = 0;
    let mut selected = Vec::new();
    for raw_line in text.split_inclusive('\n') {
        let line_end = offset + raw_line.encode_utf16().count();
        let line = raw_line
            .strip_suffix('\n')
            .unwrap_or(raw_line)
            .strip_suffix('\r')
            .unwrap_or_else(|| raw_line.trim_end_matches('\n'));
        if line.starts_with("@@ ") {
            in_hunk = true;
        }
        let is_change = in_hunk
            && ((line.starts_with('+') && !line.starts_with("+++ "))
                || (line.starts_with('-') && !line.starts_with("--- ")));
        let intersects = if selection_start == selection_end {
            selection_start >= offset && selection_start < line_end
        } else {
            selection_start < line_end && selection_end > offset
        };
        if is_change && intersects {
            selected.push((change_count, line.to_owned()));
        }
        if is_change {
            change_count += 1;
        }
        offset = line_end;
    }
    (!selected.is_empty()).then_some(selected)
}

unsafe fn discard_changes(app: &mut App) {
    let Some(selection) = app.selected_file.as_ref() else {
        set_text(app.status_text, "Select an unstaged file first.");
        return;
    };
    if selection.staged {
        set_text(app.status_text, "Select an unstaged file to discard it.");
        return;
    }
    let path = selection.path.clone();
    let prompt = wide(&format!(
        "Discard unstaged changes to '{}'? This cannot be undone.",
        path.display()
    ));
    let caption = wide("Confirm Discard");
    let parent = unsafe { GetParent(app.staged_list) };
    let answer = unsafe {
        MessageBoxW(
            parent,
            prompt.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    if answer != IDYES {
        return;
    }

    unsafe { start_local_mutation(app, LocalMutation::Discard(path)) };
}

unsafe fn commit_changes(app: &mut App) {
    let length = unsafe { GetWindowTextLengthW(app.commit_message) };
    if length <= 0 {
        set_text(app.status_text, "Enter a commit message.");
        return;
    }

    let mut buffer = vec![0u16; length as usize + 1];
    let copied =
        unsafe { GetWindowTextW(app.commit_message, buffer.as_mut_ptr(), buffer.len() as i32) };
    let message = String::from_utf16_lossy(&buffer[..copied.max(0) as usize]);
    let amend = unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;
    match app.repository.warn_before_detached_commit() {
        Ok(true) => {
            let prompt = wide(
                "HEAD is detached. Commit anyway? The new commit may be difficult to find later.",
            );
            let caption = wide("Confirm Detached-HEAD Commit");
            let parent = unsafe { GetParent(app.staged_list) };
            let answer = unsafe {
                MessageBoxW(
                    parent,
                    prompt.as_ptr(),
                    caption.as_ptr(),
                    MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                )
            };
            if answer != IDYES {
                return;
            }
        }
        Ok(false) => {}
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    }
    unsafe { start_local_mutation(app, LocalMutation::Commit { message, amend }) };
}

unsafe fn sign_off(app: &mut App) {
    let length = unsafe { GetWindowTextLengthW(app.commit_message) };
    let mut buffer = vec![0u16; length as usize + 1];
    let copied =
        unsafe { GetWindowTextW(app.commit_message, buffer.as_mut_ptr(), buffer.len() as i32) };
    let message = String::from_utf16_lossy(&buffer[..copied.max(0) as usize]);
    match app.repository.committer_identity() {
        Ok(identity) => {
            let updated = append_signoff(&message, &identity);
            if updated == message {
                set_text(app.status_text, "Sign-off already present.");
            } else {
                set_multiline_text(app.commit_message, &updated);
                set_text(app.status_text, "Added sign-off.");
                unsafe { update_actions(app) };
            }
        }
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn update_commit_label(app: &App) {
    let amend = unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;
    set_text(
        unsafe { control_by_id(app, ID_COMMIT) },
        if amend { "Amend" } else { "Commit" },
    );
}

unsafe fn toggle_amend(app: &App) {
    unsafe { update_commit_label(app) };
    let amend = unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;
    unsafe { update_actions(app) };
    if !amend || unsafe { GetWindowTextLengthW(app.commit_message) } > 0 {
        return;
    }

    match app.repository.last_commit_message() {
        Ok(message) if !message.is_empty() => set_multiline_text(app.commit_message, &message),
        Ok(_) => {}
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn show_selected_diff(app: &mut App) {
    let Some(selection) = app.selected_file.as_ref() else {
        set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_PATH) }, "");
        set_text(
            app.diff_view,
            "Select a staged or unstaged file to view its diff.",
        );
        return;
    };
    set_text(
        unsafe { control_by_id(app, ID_DIFF_HEADER_PATH) },
        &selected_file_path_text(app.repository.root(), &selection.path, false),
    );
    if selection.index_status == '?' && !selection.staged {
        match app
            .repository
            .untracked_diff_with_options(&selection.path, app.diff_options)
        {
            Ok(diff) => unsafe { set_diff_text(app.diff_view, &diff) },
            Err(error) => set_text(app.diff_view, &error.to_string()),
        }
    } else {
        match app
            .repository
            .diff_with_options(&selection.path, selection.staged, app.diff_options)
        {
            Ok(diff) if diff.is_empty() => set_text(app.diff_view, "No diff for this selection."),
            Ok(diff) => unsafe { set_diff_text(app.diff_view, &diff) },
            Err(error) => set_text(app.diff_view, &error.to_string()),
        }
    }
}

unsafe fn diff_view_position(control: Handle) -> Option<DiffViewPosition> {
    if control.is_null() {
        return None;
    }
    let mut selection_start = 0i32;
    let mut selection_end = 0i32;
    unsafe {
        SendMessageW(
            control,
            EM_GETSEL,
            &mut selection_start as *mut i32 as usize,
            &mut selection_end as *mut i32 as isize,
        );
    }
    let mut scroll = Point { x: 0, y: 0 };
    unsafe {
        SendMessageW(
            control,
            EM_GETSCROLLPOS,
            0,
            &mut scroll as *mut Point as isize,
        )
    };
    Some(DiffViewPosition {
        selection_start,
        selection_end,
        first_visible_line: unsafe { SendMessageW(control, EM_GETFIRSTVISIBLELINE, 0, 0) } as i32,
        scroll,
    })
}

unsafe fn restore_diff_view_position(control: Handle, position: DiffViewPosition) {
    let text_length = unsafe { GetWindowTextLengthW(control) };
    let (start, end) = clamp_diff_selection(
        position.selection_start,
        position.selection_end,
        text_length,
    );
    unsafe {
        SendMessageW(control, EM_SETSEL, start as usize, end as isize);
        if position.first_visible_line > 0 {
            SendMessageW(
                control,
                EM_LINESCROLL,
                0,
                position.first_visible_line as isize,
            );
        }
        SendMessageW(
            control,
            EM_SETSCROLLPOS,
            0,
            &Point {
                x: position.scroll.x.max(0),
                y: position.scroll.y.max(0),
            } as *const Point as isize,
        );
    }
}

fn clamp_diff_selection(start: i32, end: i32, text_length: i32) -> (i32, i32) {
    let start = start.clamp(0, text_length.max(0));
    (start, end.clamp(start, text_length.max(0)))
}

unsafe fn show_blame(app: &mut App) {
    let Some(selection) = app.selected_file.as_ref() else {
        set_text(app.status_text, "Select a tracked file first.");
        return;
    };
    let path = selection.path.clone();
    let blame = app.repository.head_commit_id().and_then(|commit_id| {
        let commit_id = commit_id.ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "repository has no commits")
        })?;
        app.repository.blame_file(&commit_id, &path)
    });
    match blame {
        Ok(lines) => {
            let text = lines
                .into_iter()
                .map(|line| {
                    let short = line.commit_id.chars().take(10).collect::<String>();
                    format!(
                        "{short} {:>5} {:<18} | {}",
                        line.line_number, line.author, line.text
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            set_multiline_text(app.diff_view, &text);
            set_text(
                app.status_text,
                &format!("Blame for '{}' at HEAD.", path.display()),
            );
        }
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

fn set_text(window: Handle, text: &str) {
    let text = wide(text);
    unsafe { SendMessageW(window, WM_SETTEXT, 0, text.as_ptr() as isize) };
}

fn get_text(window: Handle) -> String {
    let length = unsafe { GetWindowTextLengthW(window) };
    let mut buffer = vec![0u16; length as usize + 1];
    let copied =
        unsafe { GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32).max(0) } as usize;
    String::from_utf16_lossy(&buffer[..copied])
}

fn normalize_multiline_text(text: &str) -> String {
    let mut normalized = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' if characters.peek() == Some(&'\n') => {
                normalized.push('\r');
                normalized.push('\n');
                characters.next();
            }
            '\r' | '\n' => normalized.push_str("\r\n"),
            _ => normalized.push(character),
        }
    }
    normalized
}

unsafe fn draw_file_list_item(app: &App, draw: &DrawItemStruct) {
    const ODS_SELECTED: u32 = 0x0001;
    const TRANSPARENT: i32 = 1;
    let item = draw.item_id as usize;
    let length = unsafe { SendMessageW(draw.item_window, LB_GETTEXTLEN, item, 0) };
    if length < 0 {
        return;
    }
    let mut buffer = vec![0u16; length as usize + 1];
    unsafe {
        SendMessageW(
            draw.item_window,
            LB_GETTEXT,
            item,
            buffer.as_mut_ptr() as isize,
        );
    }
    while buffer.last() == Some(&0) {
        buffer.pop();
    }
    let label = String::from_utf16_lossy(&buffer);
    let selected = draw.item_state & ODS_SELECTED != 0;
    let background = if selected { 0x00c5_6a00 } else { 0x00ff_ffff };
    let brush = unsafe { CreateSolidBrush(background) };
    unsafe { FillRect(draw.dc, &draw.item_rect, brush) };
    if !brush.is_null() {
        unsafe { DeleteObject(brush) };
    }

    let (status_text, path) = label
        .split_once("  ")
        .map_or((label.as_str(), ""), |(prefix, path)| (prefix, path));
    let status = status_text.split_whitespace().nth(1).unwrap_or("•");
    let icon_color = match status.chars().next().unwrap_or(' ') {
        '?' => 0x001fb3d6,
        'A' => 0x00239b4e,
        'D' => 0x00484ad1,
        'R' | 'C' => 0x00ae57bb,
        'U' | '!' => 0x001f45d8,
        _ => 0x000aa3df,
    };
    let icon_size = (draw.item_rect.bottom - draw.item_rect.top - 4).clamp(16, 22);
    let icon = Rect {
        left: draw.item_rect.left + 4,
        top: draw.item_rect.top
            + ((draw.item_rect.bottom - draw.item_rect.top - icon_size) / 2).max(0),
        right: draw.item_rect.left + 4 + icon_size,
        bottom: draw.item_rect.top
            + ((draw.item_rect.bottom - draw.item_rect.top - icon_size) / 2).max(0)
            + icon_size,
    };
    let icon_brush = unsafe { CreateSolidBrush(icon_color) };
    let previous_brush = unsafe { SelectObject(draw.dc, icon_brush) };
    unsafe {
        RoundRect(draw.dc, icon.left, icon.top, icon.right, icon.bottom, 5, 5);
        SetBkMode(draw.dc, TRANSPARENT);
        SetTextColor(draw.dc, 0x00ff_ffff);
    }
    if let Some(font) = app.fonts.as_ref() {
        unsafe { SelectObject(draw.dc, font.ui) };
    }
    let status = wide(status);
    unsafe {
        let y = icon.top + 1;
        let x = icon.left + ((icon_size - 8) / 2).max(1);
        TextOutW(draw.dc, x, y, status.as_ptr(), (status.len() - 1) as i32);
        SetTextColor(draw.dc, if selected { 0x00ff_ffff } else { 0x0000_0000 });
        let path = wide(path);
        TextOutW(
            draw.dc,
            icon.right + 5,
            draw.item_rect.top + 3,
            path.as_ptr(),
            (path.len() - 1) as i32,
        );
    }
    if !icon_brush.is_null() {
        unsafe {
            SelectObject(draw.dc, previous_brush);
            DeleteObject(icon_brush);
        }
    }
}

fn set_multiline_text(window: Handle, text: &str) {
    set_text(window, &normalize_multiline_text(text));
}

fn diff_display_text(text: &str) -> String {
    let start = if text.starts_with("@@ ") {
        Some(0)
    } else {
        text.find("\n@@ ").map(|index| index + 1)
    };
    let Some(start) = start else {
        return text.to_owned();
    };
    text[start..].to_owned()
}

fn file_status_glyph(status: &FileStatus, staged: bool) -> char {
    if status.is_unmerged() {
        '!'
    } else if staged {
        '✓'
    } else if status.index_status == '?' {
        '?'
    } else {
        '•'
    }
}

unsafe fn set_diff_text(window: Handle, text: &str) {
    let text = normalize_multiline_text(&diff_display_text(text));
    set_text(window, &text);

    let mut in_hunk = false;
    let mut offset = 0usize;
    let ranges = text.split_inclusive('\n').filter_map(|raw_line| {
        let start = offset;
        offset += raw_line.encode_utf16().count();
        let line = raw_line
            .strip_suffix('\n')
            .unwrap_or(raw_line)
            .strip_suffix('\r')
            .unwrap_or(raw_line);
        let style = diff_line_style(line, in_hunk).map(|style| match style {
            DiffLineStyle::Hunk => {
                in_hunk = true;
                CharFormat2W::for_color(0x0099_2f6b, 0x00f2_dee8, true)
            }
            DiffLineStyle::Addition => CharFormat2W::for_color(0x0000_6400, 0x00e6_ffe6, false),
            DiffLineStyle::Removal => CharFormat2W::for_color(0x0000_00b4, 0x00e6_e6_ff, false),
        });
        style.map(|format| {
            let end = start
                + raw_line
                    .strip_suffix('\n')
                    .unwrap_or(raw_line)
                    .encode_utf16()
                    .count();
            (start, end.max(start + line.encode_utf16().count()), format)
        })
    });
    for (start, end, format) in ranges.collect::<Vec<_>>() {
        if start == end {
            continue;
        }
        unsafe {
            SendMessageW(window, EM_SETSEL, start, end as isize);
            SendMessageW(
                window,
                EM_SETCHARFORMAT,
                SCF_SELECTION,
                &format as *const CharFormat2W as isize,
            );
        }
    }
    unsafe { SendMessageW(window, EM_SETSEL, 0, 0) };
    let parent = unsafe { GetParent(window) };
    unsafe {
        PostMessageW(parent, WM_APP_GUTTER, 0, 0);
        InvalidateRect(GetDlgItem(parent, i32::from(ID_DIFF_MAP)), null(), 1);
    }
}

fn diff_change_positions(text: &str) -> Vec<usize> {
    let mut hunks = Vec::new();
    for (line, value) in text.lines().enumerate() {
        if value.starts_with("@@ ") {
            hunks.push(line);
        }
    }
    hunks
}

unsafe fn draw_diff_map(window: Handle, app: &App) {
    let dc = unsafe { GetDC(window) };
    if dc.is_null() {
        return;
    }
    let mut rect = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe { GetClientRect(window, &mut rect) };
    let background = unsafe { CreateSolidBrush(0x00f0_f0_f0) };
    unsafe { FillRect(dc, &rect, background) };
    if !background.is_null() {
        unsafe { DeleteObject(background) };
    }
    let text = get_text(app.diff_view);
    let line_count = text.lines().count().max(1);
    let marker = unsafe { CreateSolidBrush(0x0000_8bd1) };
    for line in diff_change_positions(&text) {
        let y = rect.top + (line * (rect.bottom - rect.top).max(1) as usize / line_count) as i32;
        let item = Rect {
            left: rect.left + 1,
            top: y,
            right: rect.right - 1,
            bottom: (y + 4).min(rect.bottom),
        };
        unsafe { FillRect(dc, &item, marker) };
    }
    if !marker.is_null() {
        unsafe { DeleteObject(marker) };
    }
    unsafe { ReleaseDC(window, dc) };
}

unsafe fn activate_diff_map_position(app: &App, y: i32) -> bool {
    let map = unsafe { control_by_id(app, ID_DIFF_MAP) };
    let mut rect = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetClientRect(map, &mut rect) } == 0 {
        return false;
    }
    let text = get_text(app.diff_view);
    let height = (rect.bottom - rect.top).max(1);
    let target = y.clamp(0, height.saturating_sub(1)) as usize;
    let line_count = text.lines().count().max(1);
    let target_line = target * line_count / height as usize;
    let Some(line) = diff_change_positions(&text)
        .into_iter()
        .min_by_key(|line| line.abs_diff(target_line))
    else {
        return false;
    };
    const EM_LINEINDEX: u32 = 0x00bb;
    let caret = unsafe { SendMessageW(app.diff_view, EM_LINEINDEX, line, 0) };
    unsafe { SendMessageW(app.diff_view, EM_SETSEL, caret as usize, caret) };
    true
}

fn diff_line_numbers(text: &str) -> String {
    let mut old = None;
    let mut new = None;
    let mut output = Vec::new();
    for line in text.lines() {
        if line.starts_with("@@ ") {
            let body = line.split_whitespace().collect::<Vec<_>>();
            old = body
                .get(1)
                .and_then(|value| value.trim_start_matches('-').split(',').next())
                .and_then(|value| value.parse::<usize>().ok());
            new = body
                .get(2)
                .and_then(|value| value.trim_start_matches('+').split(',').next())
                .and_then(|value| value.parse::<usize>().ok());
            output.push(String::new());
        } else if let (Some(old_number), Some(new_number)) = (old, new) {
            if line.starts_with('+') {
                output.push(format!("     {:>5}", new_number));
                new = Some(new_number + 1);
            } else if line.starts_with('-') {
                output.push(format!("{:>5}      ", old_number));
                old = Some(old_number + 1);
            } else {
                output.push(format!("{old_number:>5} {:>5}", new_number));
                old = Some(old_number + 1);
                new = Some(new_number + 1);
            }
        } else {
            output.push(String::new());
        }
    }
    output.join("\r\n")
}

unsafe fn sync_diff_gutter(app: &App) {
    const EM_GETFIRSTVISIBLELINE: u32 = 0x00ce;
    let gutter = unsafe { control_by_id(app, ID_DIFF_GUTTER) };
    if gutter.is_null() {
        return;
    }
    let text = diff_line_numbers(&get_text(app.diff_view));
    set_multiline_text(gutter, &text);
    let first = unsafe { SendMessageW(app.diff_view, EM_GETFIRSTVISIBLELINE, 0, 0) };
    unsafe {
        SendMessageW(gutter, EM_SETSEL, 0, 0);
        SendMessageW(gutter, EM_LINESCROLL, 0, first);
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

unsafe fn create_gui_font(window: Handle, font: &GuiFont) -> Handle {
    let dpi = unsafe { GetDpiForWindow(window) }.max(96);
    let height = gui_font_height(font.size, dpi);
    let face = wide(&font.family);
    let weight = if font.bold { 700 } else { 400 };
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            u32::from(font.italic),
            0,
            0,
            1,
            0,
            0,
            5,
            0,
            face.as_ptr(),
        )
    }
}

fn main_window_labels() -> (&'static str, &'static str, &'static str) {
    (
        "Current Branch:",
        "Staged Changes (Will Commit)",
        "Unstaged Changes",
    )
}

fn commit_message_label() -> &'static str {
    "Commit Message:"
}

fn stage_changed_label() -> &'static str {
    "Stage Changed"
}

fn amend_label() -> &'static str {
    "Amend Last Commit"
}

/// Converts a Tk font size to a LOGFONT character height (negative) for `dpi`.
/// Tk treats positive sizes as points and negative sizes as pixels at 96 DPI.
fn gui_font_height(size: i16, dpi: u32) -> i32 {
    let size = i32::from(size);
    let dpi = dpi as i32;
    if size > 0 {
        -((size * dpi + 36) / 72)
    } else {
        -((-size * dpi + 48) / 96)
    }
}

/// Owns the HFONTs created for `gui.fontui`/`gui.fontdiff` and frees them on drop.
struct GuiFontHandles {
    ui: Handle,
    diff: Handle,
}

impl GuiFontHandles {
    unsafe fn new(window: Handle, ui: &GuiFont, diff: &GuiFont) -> Self {
        Self {
            ui: unsafe { create_gui_font(window, ui) },
            diff: unsafe { create_gui_font(window, diff) },
        }
    }

    fn apply(&self, ui_controls: &[Handle], diff_controls: &[Handle]) {
        for (controls, font) in [(ui_controls, self.ui), (diff_controls, self.diff)] {
            if font.is_null() {
                continue;
            }
            for &control in controls {
                if !control.is_null() {
                    unsafe { SendMessageW(control, WM_SETFONT, font as usize, 1) };
                }
            }
        }
    }

    /// Like Tk's `font_ui`, uses the UI font for every child, then the diff font for editors.
    fn apply_to_window(&self, window: Handle, diff_controls: &[Handle]) {
        if !self.ui.is_null() {
            unsafe { EnumChildWindows(window, Some(set_child_font), self.ui as isize) };
        }
        self.apply(&[], diff_controls);
    }
}

unsafe extern "system" fn set_child_font(child: Handle, font: isize) -> i32 {
    unsafe { SendMessageW(child, WM_SETFONT, font as usize, 1) };
    1
}

thread_local! {
    /// The main window's `gui.fontui` HFONT, owned by `App::fonts`, reused by modal dialogs.
    static CURRENT_UI_FONT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn clamp_modal_geometry(requested: Rect, parent: Rect, work: Rect) -> Rect {
    let work_width = (work.right - work.left).max(1);
    let work_height = (work.bottom - work.top).max(1);
    let width = (requested.right - requested.left).min(work_width).max(1);
    let height = (requested.bottom - requested.top).min(work_height).max(1);
    let desired_x = parent.left + (parent.right - parent.left - width) / 2;
    let desired_y = parent.top + (parent.bottom - parent.top - height) / 2;
    let x = desired_x.clamp(work.left, work.right - width);
    let y = desired_y.clamp(work.top, work.bottom - height);
    Rect {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

/// Applies the main window's UI font to a modal dialog, disables its owner, and shows it.
unsafe fn show_modal(parent: Handle, window: Handle) {
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    let font = CURRENT_UI_FONT.get();
    if font != 0 {
        unsafe { EnumChildWindows(window, Some(set_child_font), font as isize) };
    }
    let mut requested = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut parent_rect = requested;
    if unsafe { GetWindowRect(window, &mut requested) } != 0 {
        let monitor = unsafe { MonitorFromWindow(parent, MONITOR_DEFAULTTONEAREST) };
        let mut info = MonitorInfo {
            size: std::mem::size_of::<MonitorInfo>() as u32,
            monitor: requested,
            work: requested,
            flags: 0,
        };
        if !monitor.is_null()
            && unsafe { GetMonitorInfoW(monitor, &mut info) } != 0
            && unsafe { GetWindowRect(parent, &mut parent_rect) } != 0
        {
            let geometry = clamp_modal_geometry(requested, parent_rect, info.work);
            unsafe {
                SetWindowPos(
                    window,
                    null_mut(),
                    geometry.left,
                    geometry.top,
                    geometry.right - geometry.left,
                    geometry.bottom - geometry.top,
                    0x0004 | 0x0010,
                )
            };
        }
    }
    unsafe { EnableWindow(parent, 0) };
    unsafe { ShowWindow(window, SW_SHOW) };
}

impl Drop for GuiFontHandles {
    fn drop(&mut self) {
        for font in [self.ui, self.diff] {
            if !font.is_null() {
                unsafe { DeleteObject(font) };
            }
        }
    }
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetParent(window: Handle) -> Handle;
    fn GetDlgItem(parent: Handle, id: i32) -> Handle;
    fn GetDC(window: Handle) -> Handle;
    fn ReleaseDC(window: Handle, dc: Handle) -> i32;
    fn IsWindowEnabled(window: Handle) -> i32;
    fn GetFocus() -> Handle;
    fn CreateMenu() -> Handle;
    fn CreatePopupMenu() -> Handle;
    fn DestroyMenu(menu: Handle) -> i32;
    fn TrackPopupMenu(
        menu: Handle,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        window: Handle,
        rect: *const Rect,
    ) -> u32;
    fn AppendMenuW(menu: Handle, flags: u32, id: usize, text: *const u16) -> i32;
    fn DeleteMenu(menu: Handle, position: u32, flags: u32) -> i32;
    fn ModifyMenuW(menu: Handle, position: u32, flags: u32, id: usize, text: *const u16) -> i32;
    fn SetMenu(window: Handle, menu: Handle) -> i32;
    fn MonitorFromWindow(window: Handle, flags: u32) -> Handle;
    fn GetMonitorInfoW(monitor: Handle, info: *mut MonitorInfo) -> i32;
    fn EnableMenuItem(menu: Handle, id: u32, flags: u32) -> i32;
    fn CheckMenuItem(menu: Handle, id: u32, flags: u32) -> u32;
    fn GetMenuItemCount(menu: Handle) -> i32;
    fn GetMenuItemID(menu: Handle, position: i32) -> u32;
    fn SetWindowPos(
        window: Handle,
        insert_after: Handle,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> i32;
    fn EnumChildWindows(
        parent: Handle,
        callback: Option<unsafe extern "system" fn(Handle, isize) -> i32>,
        lparam: isize,
    ) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tk_font_sizes_scale_points_and_pixels_with_dpi() {
        assert_eq!(gui_font_height(9, 96), -12);
        assert_eq!(gui_font_height(10, 144), -20);
        assert_eq!(gui_font_height(-14, 96), -14);
        assert_eq!(gui_font_height(-14, 192), -28);
    }

    #[test]
    fn ctrl_shortcuts_map_to_win32_commands() {
        assert_eq!(win32_shortcut_command(VK_R, true), Some(ID_REFRESH));
        assert_eq!(win32_shortcut_command(VK_S, true), Some(ID_SIGN_OFF));
        assert_eq!(win32_shortcut_command(VK_RETURN, true), Some(ID_COMMIT));
        assert_eq!(win32_shortcut_command(VK_R, false), None);
        assert_eq!(
            win32_shortcut_command(VK_F, true),
            Some(ID_DIFF_SEARCH_COMMAND)
        );
        assert_eq!(
            file_list_shortcut_action(VK_SPACE, false, false),
            Some(true)
        );
        assert_eq!(
            file_list_shortcut_action(VK_RETURN, false, true),
            Some(false)
        );
        assert_eq!(file_list_shortcut_action(VK_SPACE, true, false), None);
        assert_eq!(utf16_to_byte_offset("a😀b", 2), 5);
        assert_eq!(utf16_to_byte_offset("a😀b", 3), 5);
        assert_eq!(win32_shortcut_command(0x54, true), None);
    }

    #[test]
    fn diff_view_selection_is_clamped_after_refresh() {
        assert_eq!(clamp_diff_selection(18, 26, 20), (18, 20));
        assert_eq!(clamp_diff_selection(30, 40, 20), (20, 20));
        assert_eq!(clamp_diff_selection(-4, 12, 20), (0, 12));
        assert_eq!(clamp_diff_selection(8, 3, 20), (8, 8));
    }

    #[test]
    fn pane_splitters_detect_and_clamp_mouse_drags() {
        let panes = GuiPaneGeometry {
            file_column: 320,
            staged_height: 180,
        };
        let bounds = PaneBounds {
            header_top: 116,
            list_top: 138,
            content_bottom: 720,
            gap: 8,
            min_column: 240,
            max_column: 380,
            min_list: 28,
            max_staged: 500,
        };
        assert_eq!(
            pane_drag_at(322, 240, panes, bounds),
            Some(PaneDrag::FileColumn)
        );
        assert_eq!(
            pane_drag_at(120, 322, panes, bounds),
            Some(PaneDrag::StagedHeight)
        );
        assert_eq!(pane_drag_at(120, 300, panes, bounds), None);
        assert_eq!(
            dragged_pane_geometry(panes, PaneDrag::FileColumn, 900, 300, bounds),
            GuiPaneGeometry {
                file_column: 380,
                staged_height: 180,
            }
        );
        assert_eq!(
            dragged_pane_geometry(panes, PaneDrag::StagedHeight, 120, 20, bounds),
            GuiPaneGeometry {
                file_column: 320,
                staged_height: 28,
            }
        );
    }

    #[test]
    fn branch_picker_indexes_local_then_remote_tracking_refs() {
        let local = ["main".to_owned(), "topic".to_owned()];
        let remote = [
            "refs/remotes/origin/main".to_owned(),
            "refs/remotes/origin/topic".to_owned(),
        ];
        assert_eq!(
            selected_branch_choice(&local, &remote, 1),
            Some(("topic".to_owned(), true))
        );
        assert_eq!(
            selected_branch_choice(&local, &remote, 2),
            Some(("refs/remotes/origin/main".to_owned(), false))
        );
        assert_eq!(selected_branch_choice(&local, &remote, 4), None);
    }

    #[test]
    fn checkout_revision_choices_preserve_typed_ref_boundaries() {
        let choices = checkout_revision_choices(
            &["main".to_owned()],
            &["refs/remotes/origin/topic".to_owned()],
            &["v1".to_owned()],
        );
        assert_eq!(choices.len(), 3);
        assert_eq!(
            (
                choices[0].kind,
                choices[0].label.as_str(),
                choices[0].reference.as_str()
            ),
            (RevisionKind::Local, "main", "main")
        );
        assert_eq!(
            (
                choices[1].kind,
                choices[1].label.as_str(),
                choices[1].reference.as_str()
            ),
            (
                RevisionKind::Tracking,
                "origin/topic",
                "refs/remotes/origin/topic"
            )
        );
        assert_eq!(
            (
                choices[2].kind,
                choices[2].label.as_str(),
                choices[2].reference.as_str()
            ),
            (RevisionKind::Tag, "v1", "refs/tags/v1")
        );
    }

    #[test]
    fn tools_menu_groups_effective_scopes_and_slash_paths() {
        let tool = |name: &str| GuiTool {
            name: name.to_owned(),
            command: format!("echo {name}"),
            title: None,
            prompt: None,
            confirm: false,
            needs_file: false,
            no_console: false,
            no_rescan: false,
            arg_prompt: None,
            rev_prompt: None,
            rev_unmerged: false,
        };
        let tools = [
            tool("Deploy/@BASE@"),
            tool("Database/Verify"),
            tool("System/Audit"),
        ];
        let scopes = [
            GuiToolConfigScope {
                name: tools[0].name.clone(),
                local: true,
                global: true,
                system: true,
            },
            GuiToolConfigScope {
                name: tools[1].name.clone(),
                local: false,
                global: true,
                system: true,
            },
            GuiToolConfigScope {
                name: tools[2].name.clone(),
                local: false,
                global: false,
                system: true,
            },
        ];
        let tree = tool_menu_tree(&tools, &scopes, Some("main"));
        assert_eq!(
            tree.keys().cloned().collect::<Vec<_>>(),
            ["Global", "Repository", "System"]
        );
        assert_eq!(
            tree["Repository"].children["Deploy"].children["main"].tool_index,
            Some(0)
        );
        assert_eq!(
            tree["Global"].children["Database"].children["Verify"].tool_index,
            Some(1)
        );
        assert_eq!(
            tree["System"].children["System"].children["Audit"].tool_index,
            Some(2)
        );
    }

    #[test]
    fn modal_geometry_stays_on_monitor_and_centers_on_parent() {
        let work = Rect {
            left: 1920,
            top: 0,
            right: 3520,
            bottom: 900,
        };
        let requested = Rect {
            left: 0,
            top: 0,
            right: 900,
            bottom: 920,
        };
        let parent = Rect {
            left: 2800,
            top: 150,
            right: 3400,
            bottom: 700,
        };
        let geometry = clamp_modal_geometry(requested, parent, work);
        assert_eq!(
            geometry,
            Rect {
                left: 2620,
                top: 0,
                right: 3520,
                bottom: 900,
            }
        );

        let small = Rect {
            left: 0,
            top: 0,
            right: 500,
            bottom: 400,
        };
        let centered = clamp_modal_geometry(small, parent, work);
        assert_eq!(centered.left, 2850);
        assert_eq!(centered.top, 225);
    }

    #[test]
    fn main_window_uses_tcl_section_labels() {
        assert_eq!(
            main_window_labels(),
            (
                "Current Branch:",
                "Staged Changes (Will Commit)",
                "Unstaged Changes"
            )
        );
        assert_eq!(main_window_header_colors(), (0x0090_ee_90, 0x007a_a0_ff));
        assert_eq!(commit_message_label(), "Commit Message:");
        assert_eq!(stage_changed_label(), "Stage Changed");
        assert_eq!(amend_label(), "Amend Last Commit");
        assert_eq!(main_window_diff_header_color(), 0x0000_d7_ff);
        let about = about_text();
        assert!(about.contains("Win32"));
        assert!(about.contains("Rich Edit 5.0"));
        assert!(about.contains("windows-sys 0.61"));
        let root = std::path::Path::new(r"C:\Repos\git-gui-rust");
        assert_eq!(
            main_window_title(root),
            r"git-gui-rust - Git GUI Rust (C:\Repos\git-gui-rust)"
        );
        assert_eq!(
            selected_file_path_text(root, std::path::Path::new(r"rust\src\win32.rs"), true),
            "C:/Repos/git-gui-rust/rust/src/win32.rs"
        );
        assert!(matches!(WM_MBUTTONUP, 0x0208));
        assert!(matches!(WM_MBUTTONDBLCLK, 0x0209));
    }

    #[test]
    fn focus_rescan_only_occurs_after_focus_was_lost() {
        assert!(!window_focus_regained(false, None, true));
        assert!(!window_focus_regained(false, Some(false), true));
        assert!(window_focus_regained(true, Some(false), true));
        assert!(!window_focus_regained(true, Some(true), true));
    }

    #[test]
    fn diff_display_keeps_hunks_and_file_lists_use_status_glyphs() {
        let diff = "diff --git a/demo.txt b/demo.txt\nindex 111..222 100644\n--- a/demo.txt\n+++ b/demo.txt\n@@ -1 +1 @@\n-old\n+new\n";
        assert_eq!(diff_display_text(diff), "@@ -1 +1 @@\n-old\n+new\n");
        let status = FileStatus {
            path: PathBuf::from("demo.txt"),
            index_status: 'M',
            worktree_status: ' ',
            is_submodule: false,
        };
        assert_eq!(file_status_glyph(&status, true), '✓');
        assert_eq!(file_status_glyph(&status, false), '•');
        assert_eq!(
            diff_line_style("@@ -1 +1 @@", true),
            Some(DiffLineStyle::Hunk)
        );
        assert_eq!(
            diff_line_style("+added", true),
            Some(DiffLineStyle::Addition)
        );
        assert_eq!(
            diff_line_style("-removed", true),
            Some(DiffLineStyle::Removal)
        );
        assert_eq!(diff_line_style(" context", true), None);
        assert_eq!(
            diff_line_numbers("@@ -10,3 +20,4 @@\n context\n-old\n+new\n+extra\n"),
            "\r\n   10    20\r\n   11      \r\n        21\r\n        22"
        );
        assert_eq!(diff_change_positions("one\n@@ a\nx\n@@ b\ny\n"), vec![1, 3]);
    }

    #[test]
    fn diff_navigation_wraps_between_hunks() {
        let text = "header\n@@ -1 +1 @@\na\n@@ -4 +4 @@\nb\n";
        assert_eq!(target_diff_hunk_line(text, 0, true), Some(1));
        assert_eq!(target_diff_hunk_line(text, 1, true), Some(3));
        assert_eq!(target_diff_hunk_line(text, 3, true), Some(1));
        assert_eq!(target_diff_hunk_line(text, 3, false), Some(1));
        assert_eq!(target_diff_hunk_line(text, 1, false), Some(3));
    }

    #[test]
    fn main_layout_grows_with_font_without_overlap_or_overflow() {
        let hidden: Vec<u16> = MENU_ONLY_CONTROLS
            .into_iter()
            .chain(CONFLICT_CONTROLS)
            .chain(COMPACT_MENU_CONTROLS)
            .chain(INTERNAL_TOOLBAR_CONTROLS)
            .chain([ID_HISTORY_LABEL, ID_HISTORY_LIST])
            .collect();
        let combos = [ID_BRANCH_LIST, ID_REMOTE_LIST, ID_TAG_LIST, ID_TOOL_LIST];
        for (line, width, height) in [(16, 1600, 800), (28, 1600, 800), (30, 1280, 1000)] {
            let metrics = LayoutMetrics::from_line_height(line);
            // Roughly 0.45 em per character for labels around ten characters long.
            let layout = main_layout(width, height, metrics, None, &|_| line * 9 / 2, &|id| {
                !hidden.contains(&id)
            });
            let rects: Vec<_> = layout
                .rects
                .iter()
                .map(|&(id, rect)| {
                    let height = if combos.contains(&id) {
                        rect.height - line * 12
                    } else {
                        rect.height
                    };
                    (id, LayoutRect { height, ..rect })
                })
                .collect();
            assert!(rects.len() >= 12, "{line}px: {} controls", rects.len());
            for (id, rect) in &rects {
                assert!(
                    rect.x >= 0 && rect.y >= 0 && rect.x + rect.width <= width,
                    "{line}px {width}: control {id} at {rect:?} leaves the window"
                );
                assert!(rect.width > 0 && rect.height > 0, "control {id} is empty");
            }
            for (index, (first_id, a)) in rects.iter().enumerate() {
                for (second_id, b) in &rects[index + 1..] {
                    let overlap = a.x < b.x + b.width
                        && b.x < a.x + a.width
                        && a.y < b.y + b.height
                        && b.y < a.y + a.height;
                    assert!(
                        !overlap,
                        "{line}px {width}: {first_id} {a:?} overlaps {second_id} {b:?}"
                    );
                }
            }
            let button = rects.iter().find(|(id, _)| *id == ID_REFRESH).unwrap().1;
            assert_eq!(button.height, line);
        }
        // With Tcl-style menus, the user's 16pt (28px line) font still leaves a usable diff.
        let layout = main_layout(
            1600,
            800,
            LayoutMetrics::from_line_height(28),
            None,
            &|_| 28 * 9 / 2,
            &|id| !hidden.contains(&id),
        );
        assert!(layout.rects.iter().all(|(id, _)| !hidden.contains(id)));
        assert_eq!(layout.bounds.header_top, 8);
        let diff = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_DIFF)
            .unwrap()
            .1;
        assert!(
            diff.height >= 28 * 4,
            "diff cannot show four text lines: {diff:?}"
        );
        let unstaged = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_UNSTAGED_LABEL)
            .unwrap()
            .1;
        let staged = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_STAGED_LABEL)
            .unwrap()
            .1;
        assert!(
            unstaged.y < staged.y,
            "Unstaged should be above Staged, matching Tcl: {unstaged:?}, {staged:?}"
        );
    }

    #[test]
    fn menu_bar_reaches_every_hidden_toolbar_action_once() {
        let mut ids: Vec<u16> = main_menu_items()
            .iter()
            .flat_map(|(_, items)| items.iter().map(|&(_, id)| id))
            .filter(|&id| id != 0)
            .collect();
        for id in MENU_ONLY_CONTROLS.into_iter().chain(CONFLICT_CONTROLS) {
            assert!(ids.contains(&id), "control {id} is unreachable");
        }
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "a command appears in two menus");
    }

    #[test]
    fn native_launch_options_parse_citool_and_reject_extra_forms() {
        let parse = |values: &[&str]| parse_run_options(values.iter().map(OsString::from)).unwrap();
        assert_eq!(
            parse(&["citool"]),
            RunOptions {
                repository_path: None,
                citool: true,
                amend: false,
            }
        );
        assert_eq!(
            parse(&["citool", "--amend", "C:\\repo"]),
            RunOptions {
                repository_path: Some(PathBuf::from("C:\\repo")),
                citool: true,
                amend: true,
            }
        );
        assert_eq!(
            parse(&["C:\\repo"]),
            RunOptions {
                repository_path: Some(PathBuf::from("C:\\repo")),
                citool: false,
                amend: false,
            }
        );
        assert!(parse_run_options(["citool", "--bad"].map(OsString::from)).is_err());
        assert!(parse_run_options(["citool", "one", "two"].map(OsString::from)).is_err());
        assert!(parse_run_options(["one", "two"].map(OsString::from)).is_err());
    }

    #[test]
    fn gui_tool_base_token_expands_or_reports_missing_base() {
        assert_eq!(
            resolve_gui_tool_command(Some("production".to_owned()), "git log @BASE@...HEAD")
                .unwrap(),
            "git log production...HEAD"
        );
        assert_eq!(
            resolve_gui_tool_command(None, "git status").unwrap(),
            "git status"
        );
        assert!(resolve_gui_tool_command(None, "git log @BASE@").is_err());
    }

    #[test]
    fn tag_prompt_accepts_lightweight_and_annotated_tags_but_requires_signed_message() {
        assert!(validate_tag_prompt_values("HEAD", "", false).is_ok());
        assert!(validate_tag_prompt_values("v1-base", "release", false).is_ok());
        assert!(validate_tag_prompt_values("HEAD", "release", true).is_ok());
        assert!(validate_tag_prompt_values("  ", "release", false).is_err());
        assert!(validate_tag_prompt_values("HEAD", "  ", true).is_err());
    }

    #[test]
    fn tool_prompt_labels_normalize_boolean_markers() {
        assert_eq!(tool_prompt_label("yes", "Arguments"), "Arguments");
        assert_eq!(tool_prompt_label("TRUE", "Revision"), "Revision");
        assert_eq!(tool_prompt_label("1", "Arguments"), "Arguments");
        assert_eq!(
            tool_prompt_label("Extra arguments", "Arguments"),
            "Extra arguments"
        );
    }

    #[test]
    fn tool_revision_values_keep_expressions_but_strip_full_ref_prefixes() {
        assert_eq!(
            normalize_tool_revision_value("refs/heads/feature"),
            "feature"
        );
        assert_eq!(
            normalize_tool_revision_value("refs/remotes/origin/main"),
            "origin/main"
        );
        assert_eq!(normalize_tool_revision_value("refs/tags/v1"), "v1");
        assert_eq!(normalize_tool_revision_value("HEAD~2"), "HEAD~2");
    }

    #[test]
    fn diff_caret_tracks_hunk_and_changed_line_indices() {
        let diff = "diff --git a/a.txt b/a.txt\r\n@@ -1,2 +1,2 @@\r\n-old\r\n+new\r\n keep\r\n@@ -8 +8 @@\r\n-finish\r\n+done\r\n";
        let prefix = "diff --git a/a.txt b/a.txt\r\n@@ -1,2 +1,2 @@\r\n-old\r\n";
        let caret = prefix.encode_utf16().count() + 1;
        assert_eq!(
            diff_position_at_utf16(diff, caret),
            Some(DiffPosition {
                hunk_index: Some(0),
                change: Some((1, "+new".to_owned())),
            })
        );

        let second = diff.find("+done").unwrap();
        assert_eq!(
            diff_position_at_utf16(diff, second),
            Some(DiffPosition {
                hunk_index: Some(1),
                change: Some((3, "+done".to_owned())),
            })
        );
    }

    #[test]
    fn diff_caret_uses_utf16_offsets_and_rejects_file_headers() {
        let diff = "diff --git a/a.txt b/a.txt\r\n--- a/a.txt\r\n+++ b/a.txt\r\n@@ -1 +1 @@\r\n-🦀\r\n+新\r\n";
        assert_eq!(
            diff_position_at_utf16(diff, diff.find("+++ ").unwrap()),
            Some(DiffPosition {
                hunk_index: None,
                change: None,
            })
        );
        let added = diff.find("+新").unwrap();
        let caret = diff[..added].encode_utf16().count() + 1;
        assert_eq!(
            diff_position_at_utf16(diff, caret),
            Some(DiffPosition {
                hunk_index: Some(0),
                change: Some((1, "+新".to_owned())),
            })
        );
    }

    #[test]
    fn diff_selection_collects_changed_lines_in_utf16_range() {
        let diff = "diff --git a/a.txt b/a.txt\r\n@@ -1,2 +1,2 @@\r\n-old\r\n+🦀\r\n keep\r\n-end\r\n+done\r\n";
        let start = diff[..diff.find("+🦀").unwrap()].encode_utf16().count() + 1;
        let end = diff[..diff.find("+done").unwrap()].encode_utf16().count() + 1;
        assert_eq!(
            diff_changes_in_utf16_range(diff, start, end),
            Some(vec![
                (1, "+🦀".to_owned()),
                (2, "-end".to_owned()),
                (3, "+done".to_owned()),
            ])
        );
        assert_eq!(
            diff_changes_in_utf16_range(diff, start, start),
            Some(vec![(1, "+🦀".to_owned())])
        );
        assert!(diff_changes_in_utf16_range(diff, 0, diff.find("@@ ").unwrap()).is_none());
    }

    #[test]
    fn blame_selection_uses_utf16_caret_line_mapping() {
        let text = "one\r\n🦀 blame\r\nthree\r\n";
        assert_eq!(selected_blame_index(text, 0), 0);
        assert_eq!(
            selected_blame_index(text, "one\r\n🦀".encode_utf16().count()),
            1
        );
        assert_eq!(
            selected_blame_index(text, "one\r\n🦀 blame\r\nth".encode_utf16().count()),
            2
        );
    }
}
