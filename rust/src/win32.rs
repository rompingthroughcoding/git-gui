use git_gui_rust_core::{CommitSummary, FileStatus, MergeResult, Repository};
use std::cell::RefCell;
use std::ffi::c_void;
use std::io;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

type Handle = *mut c_void;
type WindowProc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;

const WS_OVERLAPPEDWINDOW: u32 = 0x00cf_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_HSCROLL: u32 = 0x0010_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const LBS_NOTIFY: u32 = 0x0001;
const LBS_NOINTEGRALHEIGHT: u32 = 0x0100;
const CBS_DROPDOWNLIST: u32 = 0x0003;
const ES_MULTILINE: u32 = 0x0004;
const ES_WANTRETURN: u32 = 0x1000;
const ES_AUTOVSCROLL: u32 = 0x0040;
const ES_AUTOHSCROLL: u32 = 0x0080;
const ES_READONLY: u32 = 0x0800;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_COMMAND: u32 = 0x0111;
const EN_CHANGE: u16 = 0x0300;
const WM_SETFONT: u32 = 0x0030;
const WM_SETTEXT: u32 = 0x000c;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_ADDSTRING: u32 = 0x0180;
const LB_GETCURSEL: u32 = 0x0188;
const CB_ADDSTRING: u32 = 0x0143;
const CB_GETCURSEL: u32 = 0x0147;
const CB_RESETCONTENT: u32 = 0x014b;
const CB_SETCURSEL: u32 = 0x014e;
const BM_GETCHECK: u32 = 0x00f0;
const BM_SETCHECK: u32 = 0x00f1;
const LBN_SELCHANGE: u16 = 1;
const CBN_SELCHANGE: u16 = 1;
const BN_CLICKED: u16 = 0;
const BST_CHECKED: isize = 1;
const GWLP_USERDATA: i32 = -21;
const SW_SHOW: i32 = 5;
const DEFAULT_GUI_FONT: i32 = 17;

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
const MB_YESNO: u32 = 0x0004;
const MB_ICONWARNING: u32 = 0x0030;
const MB_DEFBUTTON2: u32 = 0x0100;
const IDYES: i32 = 6;

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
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
    current_head: String,
    commits: Vec<CommitSummary>,
    merge_in_progress: bool,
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
}

#[derive(Clone)]
struct DiffSelection {
    path: PathBuf,
    index_status: char,
    staged: bool,
}

#[link(name = "user32")]
unsafe extern "system" {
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
    fn DispatchMessageW(message: *const Message) -> isize;
    fn EnableWindow(window: Handle, enable: i32) -> i32;
    fn GetMessageW(message: *mut Message, window: Handle, min: u32, max: u32) -> i32;
    fn GetModuleHandleW(module_name: *const u16) -> Handle;
    fn MessageBoxW(window: Handle, text: *const u16, caption: *const u16, kind: u32) -> i32;
    fn GetWindowTextLengthW(window: Handle) -> i32;
    fn GetWindowTextW(window: Handle, text: *mut u16, max_count: i32) -> i32;
    fn GetWindowLongPtrW(window: Handle, index: i32) -> isize;
    fn MoveWindow(window: Handle, x: i32, y: i32, width: i32, height: i32, repaint: i32) -> i32;
    fn PostQuitMessage(exit_code: i32);
    fn RegisterClassW(window_class: *const WindowClassW) -> u16;
    fn SendMessageW(window: Handle, message: u32, wparam: usize, lparam: isize) -> isize;
    fn SetWindowLongPtrW(window: Handle, index: i32, value: isize) -> isize;
    fn ShowWindow(window: Handle, command: i32) -> i32;
    fn UpdateWindow(window: Handle) -> i32;
    fn TranslateMessage(message: *const Message) -> i32;
    fn GetSysColorBrush(index: i32) -> Handle;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetStockObject(object: i32) -> Handle;
}

pub fn show_error(message: &str) {
    let message = wide(message);
    let caption = wide("Git GUI Rust");
    unsafe { MessageBoxW(null_mut(), message.as_ptr(), caption.as_ptr(), 0x0010) };
}

pub fn run(repository_path: Option<PathBuf>) -> io::Result<()> {
    let repository = Repository::open(match repository_path {
        Some(path) => path,
        None => std::env::current_dir()?,
    })?;
    let app = Box::new(RefCell::new(App {
        repository,
        branches: Vec::new(),
        current_head: String::new(),
        commits: Vec::new(),
        merge_in_progress: false,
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
    }));

    unsafe {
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

        let title = wide(&format!(
            "Git GUI Rust - {}",
            app.borrow().repository.root().display()
        ));
        let window = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            100,
            100,
            1050,
            700,
            null_mut(),
            null_mut(),
            instance,
            (&*app as *const RefCell<App>).cast_mut().cast(),
        );
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }

        ShowWindow(window, SW_SHOW);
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
            TranslateMessage(message);
            DispatchMessageW(message);
        }
    }

    Ok(())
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
            ID_REFRESH | ID_STAGE | ID_UNSTAGE | ID_COMMIT | ID_STAGE_ALL | ID_UNSTAGE_ALL
            | ID_SWITCH_BRANCH | ID_AMEND_CHECK | ID_CREATE_BRANCH | ID_DELETE_BRANCH
            | ID_ABORT_MERGE | ID_MERGE_BRANCH => notification == BN_CLICKED,
            ID_STAGED_LIST | ID_UNSTAGED_LIST | ID_HISTORY_LIST => notification == LBN_SELCHANGE,
            ID_BRANCH_LIST => notification == CBN_SELCHANGE,
            ID_BRANCH_NAME => notification == EN_CHANGE,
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
        WM_SIZE => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            unsafe { resize_controls(&mut state, lparam) };
        }
        WM_COMMAND => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            unsafe { handle_command(&mut state, wparam) };
        }
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

unsafe fn create_controls(window: Handle, app: &mut App, instance: Handle) {
    let _branch_label = unsafe {
        create_control(
            window,
            "STATIC",
            "Branch",
            WS_CHILD | WS_VISIBLE,
            8,
            8,
            48,
            28,
            instance,
            0,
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
            310,
            28,
            instance,
            ID_BRANCH_NAME,
        )
    };
    let _create_branch = unsafe {
        create_control(
            window,
            "BUTTON",
            "Create & Switch",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            818,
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
            964,
            8,
            64,
            28,
            instance,
            ID_DELETE_BRANCH,
        )
    };
    app.staged_label = unsafe {
        create_control(
            window,
            "STATIC",
            "Staged Changes",
            WS_CHILD | WS_VISIBLE,
            8,
            44,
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
                | LBS_NOINTEGRALHEIGHT,
            8,
            66,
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
            "Unstaged Changes",
            WS_CHILD | WS_VISIBLE,
            8,
            330,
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
                | LBS_NOINTEGRALHEIGHT,
            8,
            352,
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
            44,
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
            44,
            112,
            580,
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
            44,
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
            66,
            660,
            140,
            instance,
            ID_HISTORY_LIST,
        )
    };
    app.diff_view = unsafe {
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
            356,
            216,
            660,
            366,
            instance,
            ID_DIFF,
        )
    };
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
            "Stage All",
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
            222,
            48,
            instance,
            ID_COMMIT_MESSAGE,
        )
    };
    app.amend_check = unsafe {
        create_control(
            window,
            "BUTTON",
            "Amend",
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

    for control in [
        app.staged_label,
        app.staged_list,
        app.unstaged_label,
        app.unstaged_list,
        app.branch_list,
        app.branch_name,
        app.history_label,
        unsafe { control_by_id(app, ID_MERGE_BRANCH) },
        unsafe { control_by_id(app, ID_ABORT_MERGE) },
        app.history_list,
        app.diff_view,
        app.commit_message,
        app.amend_check,
        app.status_text,
    ] {
        if !control.is_null() {
            let font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };
            unsafe { SendMessageW(control, WM_SETFONT, font as usize, 1) };
        }
    }
    unsafe { refresh(app) };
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

unsafe fn resize_controls(app: &mut App, dimensions: isize) {
    let width = (dimensions as u32 & 0xffff) as i32;
    let height = ((dimensions as u32 >> 16) & 0xffff) as i32;
    let list_width = (width / 3).clamp(240, 380);
    let content_height = (height - 132).max(80);
    let section_height = ((content_height - 30) / 2).max(24);
    let button_y = (height - 68).max(8);
    let status_y = (height - 34).max(button_y + 30);

    unsafe {
        MoveWindow(app.staged_label, 8, 44, list_width - 16, 20, 1);
        MoveWindow(app.staged_list, 8, 66, list_width - 16, section_height, 1);
        MoveWindow(
            app.unstaged_label,
            8,
            section_height + 74,
            list_width - 16,
            20,
            1,
        );
        MoveWindow(
            app.unstaged_list,
            8,
            section_height + 96,
            list_width - 16,
            (content_height - section_height - 82).max(24),
            1,
        );
        MoveWindow(
            app.history_label,
            list_width + 4,
            44,
            (width - list_width - 276).max(120),
            20,
            1,
        );
        MoveWindow(
            control_by_id(app, ID_MERGE_BRANCH),
            width - 256,
            44,
            112,
            20,
            1,
        );
        MoveWindow(
            control_by_id(app, ID_ABORT_MERGE),
            width - 140,
            44,
            128,
            20,
            1,
        );
        MoveWindow(
            app.history_list,
            list_width + 4,
            66,
            (width - list_width - 12).max(120),
            140,
            1,
        );
        MoveWindow(
            app.diff_view,
            list_width + 4,
            216,
            (width - list_width - 12).max(120),
            (content_height - 172).max(80),
            1,
        );
    }

    unsafe {
        MoveWindow(app.branch_list, 60, 8, 300, 240, 1);
        MoveWindow(control_by_id(app, ID_SWITCH_BRANCH), 368, 8, 120, 28, 1);
        MoveWindow(app.branch_name, 500, 8, (width - 724).max(120), 28, 1);
        MoveWindow(
            control_by_id(app, ID_CREATE_BRANCH),
            width - 216,
            8,
            140,
            28,
            1,
        );
        MoveWindow(
            control_by_id(app, ID_DELETE_BRANCH),
            width - 72,
            8,
            64,
            28,
            1,
        );
    }

    let mut x = 8;
    for (control, control_width) in [
        (ID_REFRESH, 92),
        (ID_STAGE, 92),
        (ID_UNSTAGE, 92),
        (ID_STAGE_ALL, 96),
        (ID_UNSTAGE_ALL, 112),
        (ID_DISCARD, 72),
    ] {
        unsafe {
            MoveWindow(
                control_by_id(app, control),
                x,
                button_y,
                control_width,
                28,
                1,
            )
        };
        x += control_width + 8;
    }
    unsafe {
        MoveWindow(
            app.commit_message,
            x,
            button_y - 20,
            (width - x - 200).max(100),
            48,
            1,
        );
        MoveWindow(app.amend_check, width - 192, button_y, 84, 28, 1);
        MoveWindow(
            control_by_id(app, ID_COMMIT),
            width - 104,
            button_y,
            96,
            28,
            1,
        );
        MoveWindow(app.status_text, 8, status_y, (width - 16).max(80), 24, 1);
    }
}

unsafe fn control_by_id(app: &App, id: u16) -> Handle {
    let parent = unsafe { GetParent(app.staged_list) };
    unsafe { GetDlgItem(parent, id as i32) }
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
        (ID_HISTORY_LIST, LBN_SELCHANGE) => unsafe { select_commit(app) },
        (ID_BRANCH_LIST, CBN_SELCHANGE) => unsafe { update_actions(app) },
        (ID_BRANCH_NAME, EN_CHANGE) => unsafe { update_actions(app) },
        (ID_SWITCH_BRANCH, BN_CLICKED) => unsafe { switch_branch(app) },
        (ID_MERGE_BRANCH, BN_CLICKED) => unsafe { merge_branch(app) },
        (ID_CREATE_BRANCH, BN_CLICKED) => unsafe { create_branch(app) },
        (ID_DELETE_BRANCH, BN_CLICKED) => unsafe { delete_branch(app) },
        (ID_ABORT_MERGE, BN_CLICKED) => unsafe { abort_merge(app) },
        (ID_DISCARD, BN_CLICKED) => unsafe { discard_changes(app) },
        _ => {}
    }
}

unsafe fn stage_all(app: &mut App) {
    match app.repository.stage_all() {
        Ok(()) => unsafe { refresh_status(app) },
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn unstage_all(app: &mut App) {
    match app.repository.unstage_all() {
        Ok(()) => unsafe { refresh_status(app) },
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn switch_branch(app: &mut App) {
    let selected = unsafe { SendMessageW(app.branch_list, CB_GETCURSEL, 0, 0) };
    let Some(branch) = usize::try_from(selected)
        .ok()
        .and_then(|index| app.branches.get(index))
        .cloned()
    else {
        set_text(app.status_text, "Select a local branch first.");
        return;
    };

    match app.repository.switch_branch(&branch) {
        Ok(()) => unsafe { refresh(app) },
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn merge_branch(app: &mut App) {
    let selected = unsafe { SendMessageW(app.branch_list, CB_GETCURSEL, 0, 0) };
    let Some(branch) = usize::try_from(selected)
        .ok()
        .and_then(|index| app.branches.get(index))
        .cloned()
    else {
        set_text(app.status_text, "Select a local branch first.");
        return;
    };

    match app.repository.merge_branch(&branch) {
        Ok(MergeResult::Merged) => {
            unsafe { refresh(app) };
            set_text(app.status_text, &format!("Merged '{branch}'."));
        }
        Ok(MergeResult::Conflicts) => {
            unsafe { refresh(app) };
            set_text(
                app.status_text,
                "Merge conflicts: resolve, commit, or Abort Merge.",
            );
        }
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn create_branch(app: &mut App) {
    let length = unsafe { GetWindowTextLengthW(app.branch_name) };
    if length <= 0 {
        set_text(app.status_text, "Enter a branch name.");
        return;
    }

    let mut buffer = vec![0u16; length as usize + 1];
    let copied =
        unsafe { GetWindowTextW(app.branch_name, buffer.as_mut_ptr(), buffer.len() as i32) };
    let name = String::from_utf16_lossy(&buffer[..copied.max(0) as usize]);
    match app.repository.create_and_switch_branch(&name) {
        Ok(()) => {
            set_text(app.branch_name, "");
            unsafe { refresh(app) };
        }
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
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

    match app.repository.delete_branch(&branch) {
        Ok(()) => unsafe { refresh(app) },
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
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

    match app.repository.abort_merge() {
        Ok(()) => {
            unsafe { refresh_status(app) };
            set_text(app.status_text, "Merge aborted.");
        }
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn refresh(app: &mut App) {
    unsafe { refresh_state(app, true) };
}

unsafe fn refresh_status(app: &mut App) {
    unsafe { refresh_state(app, false) };
}

unsafe fn refresh_state(app: &mut App, include_history: bool) {
    match (app.repository.snapshot(), app.repository.branches()) {
        (Ok(snapshot), Ok(branches)) => {
            let head = snapshot.head;
            let statuses = snapshot.statuses;
            let merge_in_progress = snapshot.merge_in_progress;
            app.branches = branches;
            app.current_head = head.clone();
            app.merge_in_progress = merge_in_progress;
            app.statuses = statuses;
            app.staged_indices.clear();
            app.unstaged_indices.clear();
            app.selected_file = None;
            unsafe {
                SendMessageW(app.staged_list, LB_RESETCONTENT, 0, 0);
                SendMessageW(app.unstaged_list, LB_RESETCONTENT, 0, 0);
                SendMessageW(app.branch_list, CB_RESETCONTENT, 0, 0);
                SendMessageW(app.history_list, LB_RESETCONTENT, 0, 0);
            }
            let mut selected_branch = None;
            for (index, branch) in app.branches.iter().enumerate() {
                let label = wide(branch);
                unsafe { SendMessageW(app.branch_list, CB_ADDSTRING, 0, label.as_ptr() as isize) };
                if branch == &head {
                    selected_branch = Some(index);
                }
            }
            if let Some(index) = selected_branch {
                unsafe { SendMessageW(app.branch_list, CB_SETCURSEL, index, 0) };
            }
            for (index, status) in app.statuses.iter().enumerate() {
                if status.is_staged() {
                    app.staged_indices.push(index);
                    let label = wide(&format!(
                        "{}  {}",
                        status.index_status,
                        status.path.display()
                    ));
                    unsafe {
                        SendMessageW(app.staged_list, LB_ADDSTRING, 0, label.as_ptr() as isize)
                    };
                }
                if status.is_unstaged() {
                    app.unstaged_indices.push(index);
                    let label = wide(&format!(
                        "{}  {}",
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
            set_text(
                app.staged_label,
                &format!("Staged Changes ({})", app.staged_indices.len()),
            );
            set_text(
                app.unstaged_label,
                &format!("Unstaged Changes ({})", app.unstaged_indices.len()),
            );
            if include_history {
                unsafe { refresh_history(app) };
            }
            set_text(
                app.status_text,
                &format!(
                    "{head} | {} staged, {} unstaged",
                    app.staged_indices.len(),
                    app.unstaged_indices.len()
                ),
            );
            unsafe { update_actions(app) };
            if app.statuses.is_empty() {
                set_text(app.diff_view, "Working tree is clean.");
            } else {
                set_text(
                    app.diff_view,
                    "Select a staged or unstaged file to view its diff.",
                );
            }
        }
        (Err(error), _) | (_, Err(error)) => {
            app.statuses.clear();
            app.branches.clear();
            app.current_head.clear();
            app.merge_in_progress = false;
            app.staged_indices.clear();
            app.unstaged_indices.clear();
            app.selected_file = None;
            unsafe {
                SendMessageW(app.staged_list, LB_RESETCONTENT, 0, 0);
                SendMessageW(app.unstaged_list, LB_RESETCONTENT, 0, 0);
                SendMessageW(app.branch_list, CB_RESETCONTENT, 0, 0);
                SendMessageW(app.history_list, LB_RESETCONTENT, 0, 0);
                update_actions(app);
            }
            app.commits.clear();
            set_text(app.history_label, "Recent Commits");
            set_text(app.diff_view, "Unable to load repository state.");
            set_text(app.status_text, &error.to_string());
        }
    }
}

unsafe fn refresh_history(app: &mut App) {
    match app.repository.recent_commits(30) {
        Ok(commits) => {
            app.commits = commits;
            unsafe { SendMessageW(app.history_list, LB_RESETCONTENT, 0, 0) };
            for commit in &app.commits {
                let label = wide(&format!(
                    "{}  {}  {}  ({})",
                    commit.short_hash, commit.date, commit.subject, commit.author
                ));
                unsafe { SendMessageW(app.history_list, LB_ADDSTRING, 0, label.as_ptr() as isize) };
            }
            set_text(
                app.history_label,
                &format!("Recent Commits ({})", app.commits.len()),
            );
        }
        Err(_) => {
            app.commits.clear();
            set_text(app.history_label, "Recent Commits (unavailable)");
        }
    }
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
    let branch_selection = unsafe { SendMessageW(app.branch_list, CB_GETCURSEL, 0, 0) } >= 0;
    let selected_branch =
        usize::try_from(unsafe { SendMessageW(app.branch_list, CB_GETCURSEL, 0, 0) })
            .ok()
            .and_then(|index| app.branches.get(index));
    let deletable_branch = selected_branch.is_some_and(|branch| branch != &app.current_head);
    let merge_target = deletable_branch && !app.merge_in_progress;
    let branch_name_entered = unsafe { GetWindowTextLengthW(app.branch_name) } > 0;
    let amend_available = !app.commits.is_empty();
    let amend_selected = amend_available
        && unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;

    for (id, enabled) in [
        (ID_STAGE, unstaged_selection),
        (ID_UNSTAGE, staged_selection),
        (ID_STAGE_ALL, has_unstaged),
        (ID_UNSTAGE_ALL, has_staged),
        (ID_DISCARD, unstaged_selection),
        (ID_COMMIT, has_staged || amend_selected),
        (ID_AMEND_CHECK, amend_available),
        (ID_SWITCH_BRANCH, branch_selection && !app.merge_in_progress),
        (
            ID_CREATE_BRANCH,
            branch_name_entered && !app.merge_in_progress,
        ),
        (ID_DELETE_BRANCH, deletable_branch && !app.merge_in_progress),
        (ID_MERGE_BRANCH, merge_target),
        (ID_ABORT_MERGE, app.merge_in_progress),
    ] {
        unsafe { EnableWindow(control_by_id(app, id), i32::from(enabled)) };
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
            set_multiline_text(app.diff_view, &diff);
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
    let path = selection.path.clone();
    let result = if stage {
        app.repository.stage(&path)
    } else {
        app.repository.unstage(&path)
    };
    match result {
        Ok(()) => unsafe { refresh_status(app) },
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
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

    match app.repository.discard_worktree(&path) {
        Ok(()) => unsafe { refresh_status(app) },
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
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
    match app.repository.commit(&message, amend) {
        Ok(_) => {
            let subject = message.trim().lines().next().unwrap_or("commit");
            set_text(app.commit_message, "");
            unsafe { SendMessageW(app.amend_check, BM_SETCHECK, 0, 0) };
            unsafe { update_commit_label(app) };
            unsafe { refresh(app) };
            set_text(
                app.status_text,
                &format!("{}: {subject}", if amend { "Amended" } else { "Committed" }),
            );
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
        set_text(
            app.diff_view,
            "Select a staged or unstaged file to view its diff.",
        );
        return;
    };
    if selection.index_status == '?' && !selection.staged {
        match app.repository.untracked_diff(&selection.path) {
            Ok(diff) => set_multiline_text(app.diff_view, &diff),
            Err(error) => set_text(app.diff_view, &error.to_string()),
        }
    } else {
        match app.repository.diff(&selection.path, selection.staged) {
            Ok(diff) if diff.is_empty() => set_text(app.diff_view, "No diff for this selection."),
            Ok(diff) => set_multiline_text(app.diff_view, &diff),
            Err(error) => set_text(app.diff_view, &error.to_string()),
        }
    }
}

fn set_text(window: Handle, text: &str) {
    let text = wide(text);
    unsafe { SendMessageW(window, WM_SETTEXT, 0, text.as_ptr() as isize) };
}

fn set_multiline_text(window: Handle, text: &str) {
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
    set_text(window, &normalized);
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetParent(window: Handle) -> Handle;
    fn GetDlgItem(parent: Handle, id: i32) -> Handle;
}
