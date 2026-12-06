use git_gui_rust_core::{
    BlameLine, CancellationToken, CloneMode, CommitSummary, ConflictSide, DiffOptions, FileStatus,
    GuiBehaviorOptions, GuiFont, GuiPaneGeometry, GuiTool, GuiToolConfigScope, GuiWindowGeometry,
    LastCommitMetadata, MergeResult, Repository, RepositorySnapshot, RevertUndo, SpellCheckIssue,
    StoryDetails, TreeFile, UpstreamStatus, WorktreeInfo, append_signoff, background_command,
    diff_hunk_patch, fetch_story_details, file_status_description, git_config_output,
    read_default_ado_organization, replace_spelling_issue, story_id_from_branch,
};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString, c_void};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use windows_sys::Win32::UI::Controls::{
    ICC_LISTVIEW_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, LVCF_WIDTH, LVCOLUMNW,
    LVIF_STATE, LVIF_TEXT, LVIS_FOCUSED, LVIS_SELECTED, LVIS_STATEIMAGEMASK, LVITEMW,
    LVM_DELETEITEM, LVM_ENSUREVISIBLE, LVM_GETITEMSTATE, LVM_GETNEXTITEM, LVM_INSERTCOLUMNW,
    LVM_INSERTITEMW, LVM_SETCOLUMNWIDTH, LVM_SETEXTENDEDLISTVIEWSTYLE, LVNI_SELECTED,
    LVS_EX_CHECKBOXES, LVS_NOCOLUMNHEADER, LVS_REPORT, LVS_SINGLESEL,
};

type Handle = *mut c_void;
type WindowProc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;
type SubclassProc = unsafe extern "system" fn(Handle, u32, usize, isize, usize, usize) -> isize;

const WS_OVERLAPPEDWINDOW: u32 = 0x00cf_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_HSCROLL: u32 = 0x0010_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const LBS_NOTIFY: u32 = 0x0001;
const LBS_NOINTEGRALHEIGHT: u32 = 0x0100;
const LBS_EXTENDEDSEL: u32 = 0x0800;
const LBS_OWNERDRAWFIXED: u32 = 0x0010;
const LBS_NODATA: u32 = 0x2000;
const LB_SETCOUNT: u32 = 0x01a7;
const CBS_DROPDOWNLIST: u32 = 0x0003;
const CBS_DROPDOWN: u32 = 0x0002;
const ES_MULTILINE: u32 = 0x0004;
const ES_WANTRETURN: u32 = 0x1000;
const ES_AUTOVSCROLL: u32 = 0x0040;
const ES_AUTOHSCROLL: u32 = 0x0080;
const ES_READONLY: u32 = 0x0800;
const BS_AUTOCHECKBOX: u32 = 0x0003;
const BS_OWNERDRAW: u32 = 0x000b;
const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_SIZE: u32 = 0x0005;
const WM_ACTIVATE: u32 = 0x0006;
const WM_SETREDRAW: u32 = 0x000b;
const WM_CLOSE: u32 = 0x0010;
const WM_DRAWITEM: u32 = 0x002b;
const WM_COMMAND: u32 = 0x0111;
const WM_KEYDOWN: u32 = 0x0100;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_NCDESTROY: u32 = 0x0082;
const WM_MBUTTONUP: u32 = 0x0208;
const WM_MBUTTONDBLCLK: u32 = 0x0209;
const WM_CONTEXTMENU: u32 = 0x007b;
const WM_DPICHANGED: u32 = 0x02e0;
const WM_NOTIFY: u32 = 0x004e;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_INITMENUPOPUP: u32 = 0x0117;
const WM_EXITMENULOOP: u32 = 0x0212;
const WM_APP_RELAYOUT: u32 = 0x8001;
const WM_APP_WORKER: u32 = 0x8000;
const WM_APP_REFRESH: u32 = 0x8003;
const WM_APP_DIFF: u32 = 0x8004;
const WM_APP_REPOSITORY: u32 = 0x8005;
const WM_APP_STORY: u32 = 0x8006;
const WM_APP_CLOSE_TAB: u32 = 0x8007;
const WM_APP_REPAINT: u32 = 0x8008;
const WM_APP_MOVE_TAB: u32 = 0x8009;
const WM_APP_TAB_CENTRE: u32 = 0x800a;
const WM_APP_PIN_RECENT: u32 = 0x800b;
const EN_CHANGE: u16 = 0x0300;
const VK_CONTROL: i32 = 0x11;
const VK_RETURN: usize = 0x0d;
const VK_ESCAPE: usize = 0x1b;
const VK_HOME: usize = 0x24;
const VK_LEFT: usize = 0x25;
const VK_UP: usize = 0x26;
const VK_RIGHT: usize = 0x27;
const VK_DOWN: usize = 0x28;
const VK_SPACE: usize = 0x20;
const VK_END: usize = 0x23;
const VK_R: usize = 0x52;
const VK_S: usize = 0x53;
const VK_F: usize = 0x46;
const VK_F3: usize = 0x72;
const VK_F5: usize = 0x74;
const VK_F7: usize = 0x76;
const VK_SHIFT: i32 = 0x10;
const VK_PRIOR: usize = 0x21;
const VK_NEXT: usize = 0x22;
const VK_TAB: usize = 0x09;
const WM_SETFONT: u32 = 0x0030;
const WM_GETFONT: u32 = 0x0031;
const WM_SETTEXT: u32 = 0x000c;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_ADDSTRING: u32 = 0x0180;
const LB_ITEMFROMPOINT: u32 = 0x01a9;
const LB_SETITEMHEIGHT: u32 = 0x01a0;
const LB_GETCURSEL: u32 = 0x0188;
const LB_SETCURSEL: u32 = 0x0186;
const LB_GETTOPINDEX: u32 = 0x018e;
const LB_GETSELCOUNT: u32 = 0x0190;
const LB_GETSEL: u32 = 0x0187;
const LB_GETSELITEMS: u32 = 0x0191;
const LB_SETSEL: u32 = 0x0185;
const LB_GETITEMHEIGHT: u32 = 0x01a1;
const LB_SETTOPINDEX: u32 = 0x0197;
const LB_SETHORIZONTALEXTENT: u32 = 0x0194;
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
const EM_GETCHARFORMAT: u32 = 0x043a;
const EM_SETCHARFORMAT: u32 = 0x0444;
const EM_STREAMIN: u32 = 0x0449;
const EM_EXLIMITTEXT: u32 = 0x0435;
const SF_RTF: usize = 0x0002;
const SFF_SELECTION: usize = 0x8000;
const SCF_SELECTION: usize = 0x0001;
const CFM_BOLD: u32 = 0x0000_0001;
const CFE_BOLD: u32 = 0x0000_0001;
/// Character colour follows the system window text colour, so themes stay legible.
const CFE_AUTOCOLOR: u32 = 0x4000_0000;
const CFE_ITALIC: u32 = 0x0000_0002;
const CFM_COLOR: u32 = 0x4000_0000;
const CFM_BACKCOLOR: u32 = 0x0400_0000;
const LBN_SELCHANGE: u16 = 1;
const LBN_DBLCLK: u16 = 2;
const EN_SELCHANGE: u32 = 0x0702;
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
const ID_VIRTUAL_DIFF: u16 = 417;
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
const OPTIONS_MATCH_TRACKING: u16 = 240;
const OPTIONS_RESTORE_TABS: u16 = 241;
const OPTIONS_MAX_RECENT: u16 = 242;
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
/// `WM_APP_GUTTER` wparam: the diff text changed, so rebuild the gutter labels.
const DIFF_GUTTER_TEXT_CHANGED: usize = 1;
const ID_BUSY_PROGRESS: u16 = 342;
const ID_OPEN_REPOSITORY: u16 = 350;
const ID_CLOSE_REPOSITORY: u16 = 351;
const ID_OPEN_RECENT_REPOSITORY: u16 = 404;
const ID_NEXT_REPOSITORY: u16 = 352;
const ID_PREVIOUS_REPOSITORY: u16 = 353;
const ID_REPOSITORY_TABS: u16 = 354;
const TCS_FOCUSNEVER: u32 = 0x4000;
const TCS_TOOLTIPS: u32 = 0x4000_0000;
const TCN_SELCHANGE: u32 = 0xffff_fdd9;
const TTN_GETDISPINFOW: u32 = 0xffff_fdf8;
const ID_CREATE_REPOSITORY: u16 = 355;
const ID_CLONE_REPOSITORY: u16 = 356;
const ID_CHOOSE_REPOSITORIES: u16 = 370;
const RECENT_REPOSITORY_COMMAND_BASE: u16 = 500;
const RECENT_REPOSITORY_COMMAND_COUNT: usize = 200;
const ID_PIN_REPOSITORIES: u16 = 700;
const PIN_LIST: u16 = 701;
const PIN_SAVE: u16 = 702;
const PIN_CANCEL: u16 = 703;
const PIN_MOVE_UP: u16 = 704;
const PIN_MOVE_DOWN: u16 = 705;
const PINNED_REPOSITORY_LIMIT: usize = 100;
/// Popup-local IDs for the tab context menu's worktree list (returned via TPM_RETURNCMD).
const WORKTREE_MENU_COMMAND_BASE: u16 = 0xc000;
const WORKTREE_MENU_COMMAND_COUNT: usize = 256;
const ID_EDIT_REDO: u16 = 343;
const ID_RESCAN_ALL: u16 = 344;
const ID_DIFF_CONTEXT_LESS: u16 = 345;
const ID_DIFF_CONTEXT_MORE: u16 = 346;
const ID_DIFF_WHOLE_FILE: u16 = 347;
const ID_DIFF_SIDE_BY_SIDE: u16 = 414;
const ID_DIFF_RENDERER: u16 = 416;
const CHOOSER_BROWSE: u16 = 415;
const ID_ONLINE_DOCUMENTATION: u16 = 348;
const ID_STORY_DETAILS: u16 = 392;
const ID_STORY_ASSIGNMENT: u16 = 393;
const ID_GROUP_BY_STORY: u16 = 394;
const ID_TOGGLE_STORY_GROUP: u16 = 395;
const ID_SHOW_LAST_ERROR: u16 = 396;
const DIAGNOSTIC_TEXT: u16 = 397;
const DIAGNOSTIC_CLOSE: u16 = 398;
const ID_EXPAND_ALL_STORIES: u16 = 399;
const ID_COLLAPSE_ALL_STORIES: u16 = 400;
const ID_GROUP_BY_REPOSITORY: u16 = 401;
const ID_TOGGLE_REPOSITORY_GROUP: u16 = 402;
const ID_BRANCH_VALUE: u16 = 408;
const ID_TAB_CONTROLS: u16 = 409;
const ID_DIFF_HEADER_FILE: u16 = 410;
const ID_OPEN_SELECTED_FILE: u16 = 411;
const ID_STORY_REFRESH: u16 = 412;
const ID_STORY_TITLE: u16 = 413;
const TCS_OWNERDRAWFIXED: u32 = 0x0008;
const WM_PAINT: u32 = 0x000f;
const WM_ERASEBKGND: u32 = 0x0014;
const SS_NOTIFY: u32 = 0x0100;
const SS_OWNERDRAW: u32 = 0x000d;
const SS_ENDELLIPSIS: u32 = 0x0000_4000;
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
const MENU_ONLY_CONTROLS: [u16; 14] = [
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
    ID_CHECK_SPELLING,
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
const REPOSITORY_SOURCE: u16 = 360;
const REPOSITORY_DESTINATION: u16 = 361;
const REPOSITORY_CLONE_MODE: u16 = 362;
const REPOSITORY_RECURSIVE: u16 = 363;
const REPOSITORY_OK: u16 = 364;
const REPOSITORY_CANCEL: u16 = 365;
const REPOSITORY_BROWSE_SOURCE: u16 = 383;
const REPOSITORY_BROWSE_DESTINATION: u16 = 384;
const ID_CHECK_SPELLING: u16 = 366;
const ID_OPEN_SUBMODULE: u16 = 375;
const ID_TOGGLE_SUBMODULE: u16 = 376;
const ID_WORKTREES: u16 = 377;
const WORKTREE_LIST: u16 = 378;
const WORKTREE_OPEN: u16 = 379;
const WORKTREE_CLOSE: u16 = 380;
const ID_REPOSITORY_TAB_LEFT: u16 = 381;
const ID_REPOSITORY_TAB_RIGHT: u16 = 382;
const ID_COPY_DIFF_ALL: u16 = 385;
const ID_ENCODING_DEFAULT: u16 = 386;
const ID_ENCODING_UTF8: u16 = 387;
const ID_ENCODING_WINDOWS_1252: u16 = 388;
const ID_ENCODING_WINDOWS_1255: u16 = 389;
const ID_ENCODING_SHIFT_JIS: u16 = 390;
const ID_ENCODING_ISO_8859_1: u16 = 391;
const SPELLING_LIST: u16 = 367;
const SPELLING_APPLY: u16 = 368;
const SPELLING_CLOSE: u16 = 369;
const CHOOSER_RECENT_LIST: u16 = 371;
const CHOOSER_PATH: u16 = 372;
const CHOOSER_OPEN: u16 = 373;
const CHOOSER_CANCEL: u16 = 374;
const CHOOSER_RECENT_LABEL: u16 = 405;
const CHOOSER_PATH_LABEL: u16 = 406;
const ID_REPOSITORY_PATH: u16 = 407;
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

thread_local! {
    static REPAINT_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// What each displayed tab shows, so the strip can repaint while `App` is borrowed.
    static TAB_PAINT: RefCell<Vec<RepositoryTabPaint>> = const { RefCell::new(Vec::new()) };
}

struct RepositoryTabPaint {
    text: String,
    group_color: Option<u32>,
    group_marker: Option<bool>,
}

/// Controls can paint synchronously (e.g. a static on `WM_SETTEXT`) while a handler holds
/// the app mutably borrowed. Their custom paint is then skipped but the region is already
/// validated, leaving stale pixels; queue one full repaint for after that handler returns.
unsafe fn request_deferred_repaint(main_window: Handle) {
    if !REPAINT_PENDING.replace(true) {
        unsafe { PostMessageW(main_window, WM_APP_REPAINT, 0, 0) };
    }
}

unsafe fn measure_text_width(window: Handle, font: Handle, text: &str) -> i32 {
    let dc = unsafe { GetDC(window) };
    if dc.is_null() {
        return 0;
    }
    let previous = if font.is_null() {
        null_mut()
    } else {
        unsafe { SelectObject(dc, font) }
    };
    let text = wide(text);
    let mut size = Point { x: 0, y: 0 };
    unsafe {
        GetTextExtentPoint32W(
            dc,
            text.as_ptr(),
            text.len().saturating_sub(1) as i32,
            &mut size,
        );
        if !previous.is_null() {
            SelectObject(dc, previous);
        }
        ReleaseDC(window, dc);
    }
    size.x
}

fn commit_editor_width(columns: u8, character_width: i32, available: i32) -> i32 {
    if columns == 0 {
        available
    } else {
        (i32::from(columns) * character_width + 16)
            .min(available)
            .max(character_width * 12)
            .min(available)
    }
}

fn commit_header_rects(
    editor: LayoutRect,
    label_height: i32,
    amend_width: i32,
    gap: i32,
) -> (LayoutRect, LayoutRect) {
    let amend_width = amend_width.min(editor.width).max(1);
    let amend = LayoutRect {
        x: editor.x + editor.width - amend_width,
        y: editor.y - label_height,
        width: amend_width,
        height: label_height,
    };
    let label = LayoutRect {
        x: editor.x,
        y: amend.y,
        width: (amend.x - editor.x - gap).max(1),
        height: label_height,
    };
    (label, amend)
}

fn file_list_split_height(
    available: i32,
    unstaged_count: usize,
    staged_count: usize,
    row_height: i32,
) -> i32 {
    let available = available.max(1);
    let minimum = (row_height * 3).min(available / 2).max(1);
    let maximum = (available - minimum).max(minimum);
    let unstaged_wanted = row_height * unstaged_count.max(3) as i32;
    let staged_wanted = row_height * staged_count.max(3) as i32;
    (available * unstaged_wanted / (unstaged_wanted + staged_wanted).max(1)).clamp(minimum, maximum)
}

fn file_list_row_height(line_height: i32) -> i32 {
    line_height.max(8) + 4
}

unsafe fn disable_tab_grouping(app: &mut App) {
    if !app.group_by_story && !app.group_by_repository {
        return;
    }
    app.group_by_story = false;
    app.group_by_repository = false;
    restore_repository_tab_order(app);
    unsafe { rebuild_repository_tabs(app) };
    unsafe { update_actions(app) };
    persist_win32_session(app);
    set_text(
        app.status_text,
        "Tab grouping disabled; tab order restored.",
    );
}

unsafe fn toggle_repository_grouping(app: &mut App) {
    app.group_by_repository = !app.group_by_repository;
    if app.group_by_repository {
        app.group_by_story = false;
        sort_repository_tabs(app);
    } else {
        restore_repository_tab_order(app);
    }
    unsafe { rebuild_repository_tabs(app) };
    unsafe { update_actions(app) };
    persist_win32_session(app);
    set_text(
        app.status_text,
        if app.group_by_repository {
            "Tabs grouped and ordered by repository."
        } else {
            "Repository grouping disabled; tab order restored."
        },
    );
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

#[repr(C)]
struct HighContrastW {
    size: u32,
    flags: u32,
    scheme: *const u16,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SystemParametersInfoW(
        action: u32,
        parameter: u32,
        parameter_data: *mut std::ffi::c_void,
        update: u32,
    ) -> i32;
}

unsafe fn high_contrast_enabled() -> bool {
    const SPI_GETHIGHCONTRAST: u32 = 0x0042;
    const HCF_HIGHCONTRASTON: u32 = 0x0001;
    let mut high_contrast = HighContrastW {
        size: std::mem::size_of::<HighContrastW>() as u32,
        flags: 0,
        scheme: null(),
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            high_contrast.size,
            &mut high_contrast as *mut HighContrastW as *mut std::ffi::c_void,
            0,
        ) != 0
            && high_contrast.flags & HCF_HIGHCONTRASTON != 0
    }
}

fn main_window_title(root: &std::path::Path) -> String {
    let name = root
        .file_name()
        .unwrap_or(root.as_os_str())
        .to_string_lossy();
    format!(
        "{name} - Git GUI Rust v{} ({})",
        env!("CARGO_PKG_VERSION"),
        root.display()
    )
}

fn default_win32_session_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .map(|path| path.join("GitGuiRust").join("win32-session.json"))
}

fn read_win32_session(path: &PathBuf) -> io::Result<Option<Win32SavedSession>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let session = serde_json::from_slice::<Win32SavedSession>(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if !is_supported_win32_session_version(session.version) || session.repositories.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported or empty Win32 repository session",
        ));
    }
    Ok(Some(session))
}

fn is_supported_win32_session_version(version: u32) -> bool {
    matches!(version, 1 | 2 | 3 | 4)
}

fn parse_diff_renderer(value: &str) -> io::Result<DiffRenderer> {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(DiffRenderer::Auto),
        "rtf" => Ok(DiffRenderer::Rtf),
        "virtual" => Ok(DiffRenderer::Virtual),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "gui.diffrenderer must be auto, rtf, or virtual",
        )),
    }
}

fn read_global_diff_renderer() -> io::Result<Option<DiffRenderer>> {
    let output = git_config_output(None, &["--global", "--get", "gui.diffrenderer"])?;
    if output.status.success() {
        parse_diff_renderer(&String::from_utf8_lossy(&output.stdout)).map(Some)
    } else if output.status.code() == Some(1) {
        Ok(None)
    } else {
        Err(io::Error::other(format!(
            "Could not read gui.diffrenderer: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

fn write_global_diff_renderer(renderer: DiffRenderer) -> io::Result<()> {
    let output = git_config_output(
        None,
        &["--global", "gui.diffrenderer", renderer.config_value()],
    )?;
    if output.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "Could not save gui.diffrenderer: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

fn recent_repository_command_index(command: u16) -> Option<usize> {
    (RECENT_REPOSITORY_COMMAND_BASE
        ..RECENT_REPOSITORY_COMMAND_BASE + RECENT_REPOSITORY_COMMAND_COUNT as u16)
        .contains(&command)
        .then(|| usize::from(command - RECENT_REPOSITORY_COMMAND_BASE))
}

fn write_win32_session(path: &PathBuf, session: &Win32SavedSession) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "session file has no parent"))?;
    fs::create_dir_all(parent)?;
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(
        &temporary,
        serde_json::to_vec(session)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
    )?;
    if path.exists() {
        fs::remove_file(path)?;
    }
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

fn persist_win32_session(app: &App) {
    let Some(path) = app.session_file.as_ref() else {
        return;
    };
    let active = app.repository.root().to_string_lossy().into_owned();
    let current_draft = get_text(app.commit_message);
    let current_amend = unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;
    let session = Win32SavedSession {
        version: 4,
        repositories: app
            .repository_order
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        active_repository: active,
        tabs: app
            .repos
            .iter()
            .enumerate()
            .map(|(index, repo)| Win32SavedTab {
                repository: repo.repository.root().to_string_lossy().into_owned(),
                commit_draft: if index == app.active_repo {
                    current_draft.clone()
                } else {
                    repo.commit_draft.clone()
                },
                amend_draft: if index == app.active_repo {
                    current_amend
                } else {
                    repo.amend_draft
                },
                new_commit_draft: repo.new_commit_draft.clone(),
                story_override: repo.story_override.clone(),
                current_branch: repo.current_head.clone(),
            })
            .collect(),
        group_by_story: app.group_by_story,
        collapsed_stories: app.collapsed_stories.iter().cloned().collect(),
        collapsed_repositories: app
            .collapsed_repositories
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        group_by_repository: app.group_by_repository,
        tab_grouping: Some(
            if app.group_by_story {
                "story"
            } else if app.group_by_repository {
                "repository"
            } else {
                "none"
            }
            .to_owned(),
        ),
        diff_side_by_side: app.diff_side_by_side,
        diff_renderer: app.diff_renderer,
    };
    if let Err(error) = write_win32_session(path, &session) {
        set_text(app.status_text, &format!("Could not save session: {error}"));
    }
}

fn selected_file_path_text(root: &std::path::Path, path: &std::path::Path, unix: bool) -> String {
    let text = root.join(path).to_string_lossy().into_owned();
    if unix {
        text.replace('\\', "/")
    } else {
        text.replace('/', "\\")
    }
}

fn repository_path_text(path: &std::path::Path) -> String {
    format!("Repository: {}", path.to_string_lossy().replace('/', "\\"))
}

unsafe fn copy_selected_file_path(app: &App, unix: bool) {
    let Some(selection) = app.selected_file.clone() else {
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
    return result;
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

#[repr(C)]
struct TabControlItemW {
    mask: u32,
    state: u32,
    state_mask: u32,
    text: *mut u16,
    text_max: i32,
    image: i32,
    lparam: isize,
}

#[repr(C)]
struct NmHdr {
    window_from: Handle,
    id_from: usize,
    code: u32,
}

#[repr(C)]
struct NmTooltipDispInfoW {
    header: NmHdr,
    text: *mut u16,
    text_buffer: [u16; 80],
    instance: Handle,
    flags: u32,
    lparam: isize,
}

#[repr(C)]
struct TrackMouseEvent {
    size: u32,
    flags: u32,
    track: Handle,
    hover_time: u32,
}

#[repr(C)]
struct BrowseInfoW {
    owner: Handle,
    pidl_root: Handle,
    display_name: *mut u16,
    title: *const u16,
    flags: u32,
    callback: Option<unsafe extern "system" fn(Handle, u32, isize, isize) -> i32>,
    callback_data: isize,
    image: i32,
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

#[repr(C, packed(4))]
struct EditStreamW {
    cookie: usize,
    error: u32,
    callback: Option<unsafe extern "system" fn(usize, *mut u8, i32, *mut i32) -> u32>,
}

struct RtfStreamState<'a> {
    data: &'a [u8],
    offset: usize,
}

unsafe extern "system" fn stream_rtf_chunk(
    cookie: usize,
    buffer: *mut u8,
    capacity: i32,
    copied: *mut i32,
) -> u32 {
    if cookie == 0 || buffer.is_null() || copied.is_null() || capacity <= 0 {
        return 1;
    }
    let state = unsafe { &mut *(cookie as *mut RtfStreamState<'_>) };
    let count = capacity
        .min(i32::try_from(state.data.len().saturating_sub(state.offset)).unwrap_or(i32::MAX))
        as usize;
    if count == 0 {
        unsafe { copied.write(0) };
        return 0;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(state.data.as_ptr().add(state.offset), buffer, count);
        copied.write(count as i32);
    }
    state.offset += count;
    0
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

    unsafe fn rich_edit_rtf_font(window: Handle) -> (String, i32, u32) {
        let mut format: CharFormat2W = unsafe { std::mem::zeroed() };
        format.size = std::mem::size_of::<CharFormat2W>() as u32;
        unsafe { SendMessageW(window, EM_GETCHARFORMAT, 0, &mut format as *mut _ as isize) };
        let face = format
            .face_name
            .iter()
            .copied()
            .take_while(|character| *character != 0)
            .collect::<Vec<_>>();
        (
            if face.is_empty() {
                "Courier New".to_owned()
            } else {
                String::from_utf16_lossy(&face)
            },
            // CHARFORMAT heights are twips; RTF `\fs` is half-points (10 twips each).
            ((format.height + 5) / 10).max(12),
            format.effects & (CFE_BOLD | CFE_ITALIC),
        )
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

struct Win32RepoState {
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
    statuses: Vec<FileStatus>,
    staged_indices: Vec<usize>,
    unstaged_indices: Vec<usize>,
    staged_labels: Vec<String>,
    unstaged_labels: Vec<String>,
    staged_nested_rows: std::collections::HashSet<usize>,
    unstaged_nested_rows: std::collections::HashSet<usize>,
    expanded_submodules: HashMap<PathBuf, Vec<FileStatus>>,
    selected_file: Option<DiffSelection>,
    diff_search: String,
    comment_prefix: String,
    commit_draft: String,
    amend_draft: bool,
    new_commit_draft: Option<String>,
    amend_metadata: Option<LastCommitMetadata>,
    last_revert: Option<RevertUndo>,
    diff_options: DiffOptions,
    diff_tab_size: usize,
    file_encoding_overrides: HashMap<PathBuf, String>,
    story_id: Option<String>,
    story_override: Option<String>,
    ado_organization: Option<String>,
    story_details: Win32StoryDetailsState,
}

#[derive(Default)]
enum Win32StoryDetailsState {
    #[default]
    Idle,
    Loading,
    Ready(StoryDetails),
    Error(String),
}

impl Win32RepoState {
    fn new(repository: Repository) -> Self {
        Self {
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
            statuses: Vec::new(),
            staged_indices: Vec::new(),
            unstaged_indices: Vec::new(),
            staged_labels: Vec::new(),
            unstaged_labels: Vec::new(),
            staged_nested_rows: std::collections::HashSet::new(),
            unstaged_nested_rows: std::collections::HashSet::new(),
            expanded_submodules: HashMap::new(),
            selected_file: None,
            diff_search: String::new(),
            comment_prefix: "#".to_owned(),
            commit_draft: String::new(),
            amend_draft: false,
            new_commit_draft: None,
            amend_metadata: None,
            last_revert: None,
            diff_options: DiffOptions::default(),
            diff_tab_size: 8,
            file_encoding_overrides: HashMap::new(),
            story_id: None,
            story_override: None,
            ado_organization: None,
            story_details: Win32StoryDetailsState::Idle,
        }
    }
}

struct App {
    repos: Vec<Win32RepoState>,
    repository_order: Vec<PathBuf>,
    collapsed_stories: std::collections::HashSet<String>,
    collapsed_repositories: std::collections::HashSet<PathBuf>,
    last_diagnostic: Option<String>,
    active_repo: usize,
    repository_tabs: Handle,
    repository_tab_drag: Option<usize>,
    recent_menu: Handle,
    recent_repositories: Vec<String>,
    tool_menu: Handle,
    staged_label: Handle,
    staged_list: Handle,
    unstaged_label: Handle,
    unstaged_list: Handle,
    branch_list: Handle,
    branch_name: Handle,
    history_label: Handle,
    history_list: Handle,
    diff_view: Handle,
    virtual_diff: Handle,
    virtual_diff_active: bool,
    virtual_diff_lines: Vec<VirtualDiffLine>,
    virtual_diff_search_active: Option<(usize, usize, usize)>,
    virtual_diff_text_selection: Option<VirtualTextSelection>,
    virtual_diff_pending_mouse: Option<VirtualTextPosition>,
    virtual_diff_drag_point: Option<(i32, i32)>,
    virtual_diff_last_double_click: Option<(i32, VirtualTextPosition)>,
    diff_tooltip: Handle,
    diff_tooltip_line: Option<isize>,
    status_text: Handle,
    commit_message: Handle,
    commit_message_columns: u8,
    amend_check: Handle,
    window_was_focused: bool,
    /// Child control that had keyboard focus when the window was deactivated.
    saved_focus: Handle,
    window_focused: Option<bool>,
    worker: Option<Receiver<WorkerResult>>,
    worker_token: Option<CancellationToken>,
    worker_cancellable: bool,
    repository_receiver: Option<Receiver<RepositoryWorkerResult>>,
    refresh_receiver: Option<Receiver<RefreshResult>>,
    refresh_generation: u64,
    refresh_pending: usize,
    refresh_total: usize,
    diff_receiver: Option<Receiver<DiffWorkerResult>>,
    diff_generation: u64,
    diff_is_binary: bool,
    diff_uses_textconv: bool,
    diff_legacy_encoding: Option<&'static str>,
    diff_restore_position: Option<DiffViewPosition>,
    virtual_diff_restore: Option<(usize, usize, Vec<usize>)>,
    diff_source: String,
    full_diff_source: String,
    diff_display_lines: Vec<DiffDisplayLine>,
    diff_side_by_side: bool,
    diff_renderer: DiffRenderer,
    /// Gutter label for each line of the diff view, rebuilt whenever its text changes.
    diff_gutter_lines: Vec<String>,
    story_receiver: Option<Receiver<StoryWorkerResult>>,
    story_generation: u64,
    show_story_details_after_load: bool,
    group_by_story: bool,
    group_by_repository: bool,
    pane_geometry: Option<GuiPaneGeometry>,
    autosize_file_lists: bool,
    file_column_pinned: bool,
    file_list_split_pinned: bool,
    pane_drag: Option<PaneDrag>,
    pane_bounds: Option<PaneBounds>,
    fonts: Option<GuiFontHandles>,
    citool: bool,
    citool_amend: bool,
    citool_committed: bool,
    session_file: Option<PathBuf>,
    startup_warning: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Win32SavedSession {
    version: u32,
    repositories: Vec<String>,
    active_repository: String,
    #[serde(default)]
    tabs: Vec<Win32SavedTab>,
    #[serde(default)]
    group_by_story: bool,
    #[serde(default)]
    collapsed_stories: Vec<String>,
    #[serde(default)]
    collapsed_repositories: Vec<String>,
    #[serde(default)]
    group_by_repository: bool,
    #[serde(default)]
    tab_grouping: Option<String>,
    #[serde(default)]
    diff_side_by_side: bool,
    #[serde(default)]
    diff_renderer: DiffRenderer,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum DiffRenderer {
    #[default]
    Auto,
    Rtf,
    Virtual,
}

impl DiffRenderer {
    fn next(self) -> Self {
        match self {
            Self::Auto => Self::Rtf,
            Self::Rtf => Self::Virtual,
            Self::Virtual => Self::Auto,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Rtf => "RTF",
            Self::Virtual => "Virtual",
        }
    }

    fn config_value(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Rtf => "rtf",
            Self::Virtual => "virtual",
        }
    }
}

struct DiagnosticPrompt {
    done: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Win32SavedTab {
    repository: String,
    #[serde(default)]
    commit_draft: String,
    #[serde(default)]
    amend_draft: bool,
    #[serde(default)]
    new_commit_draft: Option<String>,
    #[serde(default)]
    story_override: Option<String>,
    #[serde(default)]
    current_branch: String,
}

impl std::ops::Deref for App {
    type Target = Win32RepoState;

    fn deref(&self) -> &Self::Target {
        &self.repos[self.active_repo]
    }
}

impl std::ops::DerefMut for App {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.repos[self.active_repo]
    }
}

impl App {
    fn add_repository(&mut self, repository: Repository) -> usize {
        if let Some(index) = Self::repository_index(&self.repos, repository.root()) {
            index
        } else {
            self.repos.push(Win32RepoState::new(repository));
            self.repository_order
                .push(self.repos.last().unwrap().repository.root().to_path_buf());
            self.repos.len() - 1
        }
    }

    fn repository_index(repositories: &[Win32RepoState], root: &std::path::Path) -> Option<usize> {
        repositories
            .iter()
            .position(|state| state.repository.root() == root)
    }

    fn activate_repository(&mut self, index: usize) -> bool {
        if index < self.repos.len() {
            self.active_repo = index;
            true
        } else {
            false
        }
    }
}

unsafe fn switch_repository(app: &mut App, index: usize) -> bool {
    if index == app.active_repo || index >= app.repos.len() {
        return false;
    }
    app.repo_mut().commit_draft = get_text(app.commit_message);
    app.repo_mut().amend_draft =
        unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;
    if !app.activate_repository(index) {
        return false;
    }
    let selected = repository_display_indices(app)
        .iter()
        .position(|repository_index| *repository_index == app.active_repo)
        .unwrap_or(0);
    unsafe { SendMessageW(app.repository_tabs, 0x130c, selected, 0) };
    app.show_story_details_after_load = false;
    let draft = app.repo().commit_draft.clone();
    let amend = app.repo().amend_draft;
    set_multiline_text(app.commit_message, &draft);
    unsafe { style_commit_message(app) };
    unsafe {
        SendMessageW(app.amend_check, BM_SETCHECK, usize::from(amend), 0);
        update_commit_label(app);
        clear_repository_controls(app);
        // Like Tcl's per-tab frames: show the tab's cached lists in its own layout (e.g.
        // with or without a Story row) immediately, instead of the previous tab's geometry
        // and empty lists until the background refresh completes.
        rebuild_file_lists(app);
        relayout(app);
        refresh(app);
        request_deferred_repaint(GetParent(app.staged_list));
    }
    persist_win32_session(app);
    true
}

unsafe fn clear_repository_controls(app: &mut App) {
    app.staged_indices.clear();
    app.unstaged_indices.clear();
    app.staged_labels.clear();
    app.unstaged_labels.clear();
    app.staged_nested_rows.clear();
    app.unstaged_nested_rows.clear();
    app.selected_file = None;
    app.diff_is_binary = false;
    app.diff_uses_textconv = false;
    app.diff_legacy_encoding = None;
    unsafe {
        SendMessageW(app.staged_list, LB_RESETCONTENT, 0, 0);
        SendMessageW(app.unstaged_list, LB_RESETCONTENT, 0, 0);
        SendMessageW(app.branch_list, CB_RESETCONTENT, 0, 0);
        SendMessageW(app.remote_list(), CB_RESETCONTENT, 0, 0);
        SendMessageW(app.tag_list(), CB_RESETCONTENT, 0, 0);
        SendMessageW(tool_list(app), CB_RESETCONTENT, 0, 0);
        SendMessageW(app.history_list, LB_RESETCONTENT, 0, 0);
        set_text(
            control_by_id(app, ID_REPOSITORY_PATH),
            &repository_path_text(app.repository.root()),
        );
        set_text(control_by_id(app, ID_BRANCH_VALUE), &app.current_head);
        update_story_controls(app);
        update_commit_label(app);
        set_text(control_by_id(app, ID_DIFF_HEADER_STATUS), "");
        set_text(control_by_id(app, ID_DIFF_HEADER_FILE), "");
        set_text(control_by_id(app, ID_DIFF_HEADER_PATH), "");
        set_diff_message(
            app,
            "Scanning this repository. Select a file after refresh completes.",
        );
        InvalidateRect(control_by_id(app, ID_DIFF_MAP), null(), 1);
    }
}

unsafe fn choose_repository_folder_titled(
    owner: Handle,
    window_title: &str,
) -> io::Result<Option<PathBuf>> {
    const BIF_RETURNONLYFSDIRS: u32 = 0x0001;
    let title = wide(window_title);
    let mut display = [0u16; 260];
    let mut info = BrowseInfoW {
        owner,
        pidl_root: null_mut(),
        display_name: display.as_mut_ptr(),
        title: title.as_ptr(),
        flags: BIF_RETURNONLYFSDIRS | 0x0040,
        callback: None,
        callback_data: 0,
        image: 0,
    };
    let item = unsafe { SHBrowseForFolderW(&mut info) };
    if item.is_null() {
        return Ok(None);
    }
    let mut path = [0u16; 32768];
    let result = unsafe { SHGetPathFromIDListW(item, path.as_mut_ptr()) };
    unsafe { CoTaskMemFree(item) };
    if result == 0 {
        return Err(io::Error::other("Selected folder has no filesystem path."));
    }
    let length = path
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(path.len());
    Ok(Some(PathBuf::from(String::from_utf16_lossy(
        &path[..length],
    ))))
}

fn same_recent_repository_path(first: &str, second: &str) -> bool {
    first
        .replace('\\', "/")
        .eq_ignore_ascii_case(&second.replace('\\', "/"))
}

fn merge_recent_repository_paths(
    app_paths: &[String],
    configured: &[String],
    limit: usize,
) -> Vec<String> {
    let mut paths = Vec::new();
    for path in app_paths.iter().chain(configured.iter()) {
        if !path.is_empty() {
            paths.retain(|existing: &String| !same_recent_repository_path(existing, path));
            paths.push(path.clone());
        }
    }
    paths.into_iter().rev().take(limit).collect()
}

fn pinned_and_recent_repository_paths(
    pinned: &[String],
    open: &[String],
    configured: &[String],
    limit: usize,
) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for path in pinned {
        if !path.is_empty()
            && !paths
                .iter()
                .any(|existing| same_recent_repository_path(existing, path))
        {
            paths.push(path.clone());
        }
    }
    let recent = merge_recent_repository_paths(open, configured, usize::MAX);
    paths.extend(
        recent
            .into_iter()
            .filter(|path| {
                !pinned
                    .iter()
                    .any(|pin| same_recent_repository_path(pin, path))
            })
            .take(limit.min(100)),
    );
    paths
}

fn read_pinned_repository_paths() -> io::Result<Vec<String>> {
    read_pinned_repository_paths_with(&|| background_command("git"))
}

fn read_pinned_repository_paths_with(
    git: &impl Fn() -> std::process::Command,
) -> io::Result<Vec<String>> {
    let output = git()
        .args([
            "config",
            "--global",
            "--null",
            "--get-all",
            "gui.pinnedrepo",
        ])
        .output()?;
    if !output.status.success() && output.status.code() != Some(1) {
        return Err(io::Error::other(format!(
            "Could not read pinned repositories: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let paths = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|value| !value.is_empty())
        .map(|value| String::from_utf8_lossy(value).into_owned())
        .collect::<Vec<_>>();
    if paths.len() > PINNED_REPOSITORY_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "More than 100 gui.pinnedrepo entries are configured; remove extra entries to use Open Recent.",
        ));
    }
    Ok(paths)
}

fn toggle_pinned_repository_with(
    path: &str,
    git: &impl Fn() -> std::process::Command,
) -> io::Result<bool> {
    let pinned = read_pinned_repository_paths_with(git)?;
    let matches = pinned
        .iter()
        .filter(|existing| same_recent_repository_path(existing, path))
        .collect::<Vec<_>>();
    let pinning = matches.is_empty();
    if pinning && pinned.len() >= PINNED_REPOSITORY_LIMIT {
        return Err(io::Error::other("At most 100 repositories can be pinned."));
    }
    let mut values = Vec::new();
    if pinning {
        values.push(path);
    } else {
        for value in matches {
            if !values.contains(&value.as_str()) {
                values.push(value.as_str());
            }
        }
    }
    for value in values {
        let mut command = git();
        command.args(["config", "--global"]);
        if pinning {
            command.args(["--add", "gui.pinnedrepo", value]);
        } else {
            command.args(["--fixed-value", "--unset-all", "gui.pinnedrepo", value]);
        }
        let output = command.output()?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "Could not update pinned repositories: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
    }
    Ok(pinning)
}

fn save_pinned_repositories_with(
    original: &[String],
    selected: &[String],
    git: &impl Fn() -> std::process::Command,
) -> io::Result<()> {
    if selected.len() > PINNED_REPOSITORY_LIMIT {
        return Err(io::Error::other("At most 100 repositories can be pinned."));
    }
    if read_pinned_repository_paths_with(git)? != original {
        return Err(io::Error::other(
            "Pinned repositories changed while the dialog was open. Reopen it and try again.",
        ));
    }
    let removed = original.iter().filter(|path| {
        !selected
            .iter()
            .any(|value| same_recent_repository_path(value, path))
    });
    let mut processed: Vec<&str> = Vec::new();
    for path in removed {
        if processed
            .iter()
            .any(|value| same_recent_repository_path(value, path))
        {
            continue;
        }
        if let Err(error) = toggle_pinned_repository_with(path, git) {
            return Err(io::Error::other(format!(
                "Could not save all pins; some changes may already have been saved: {error}"
            )));
        }
        processed.push(path);
    }
    let mut remaining: Vec<&String> = Vec::new();
    for path in original {
        if selected
            .iter()
            .any(|value| same_recent_repository_path(value, path))
            && !remaining
                .iter()
                .any(|value| same_recent_repository_path(value, path))
        {
            remaining.push(path);
        }
    }
    let mut position = 0;
    let mut prefix_len = 0;
    for path in selected {
        let Some(offset) = remaining[position..]
            .iter()
            .position(|value| same_recent_repository_path(value, path))
        else {
            break;
        };
        position += offset + 1;
        prefix_len += 1;
    }
    for path in &selected[prefix_len..] {
        let result = (|| {
            if original
                .iter()
                .any(|value| same_recent_repository_path(value, path))
            {
                toggle_pinned_repository_with(path, git)?;
            }
            toggle_pinned_repository_with(path, git)?;
            Ok::<(), io::Error>(())
        })();
        if let Err(error) = result {
            return Err(io::Error::other(format!(
                "Could not save all pins; some changes may already have been saved: {error}"
            )));
        }
    }
    Ok(())
}

fn run_repository_operation(operation: RepositoryPromptOperation) -> RepositoryWorkerResult {
    let (path, result) = match operation {
        RepositoryPromptOperation::Create(path) => {
            let result = Repository::create(&path);
            (path, result)
        }
        RepositoryPromptOperation::Clone {
            source,
            path,
            mode,
            recursive,
        } => {
            let result = Repository::clone_from(
                &source,
                &path,
                mode,
                recursive,
                &CancellationToken::default(),
            );
            (path, result)
        }
    };
    RepositoryWorkerResult {
        results: vec![(path, result)],
    }
}

fn read_recent_repository_paths() -> io::Result<Vec<String>> {
    let output = background_command("git")
        .args([
            "config",
            "--global",
            "--null",
            "--get-all",
            "gui.recentrepo",
        ])
        .output()?;
    if !output.status.success() && output.status.code() != Some(1) {
        return Err(io::Error::other(format!(
            "Could not read recent repositories: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|value| !value.is_empty())
        .map(|value| String::from_utf8_lossy(value).into_owned())
        .collect())
}

fn read_recent_repository_limit() -> io::Result<usize> {
    let output = background_command("git")
        .args(["config", "--global", "--get", "gui.maxrecentrepo"])
        .output()?;
    if output.status.code() == Some(1) {
        return Ok(10);
    }
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read gui.maxrecentrepo: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let limit = value.parse::<usize>().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid gui.maxrecentrepo value '{value}'"),
        )
    })?;
    if limit > 100 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "gui.maxrecentrepo must be between 0 and 100",
        ));
    }
    Ok(limit)
}

fn write_recent_repository_limit(limit: usize) -> io::Result<()> {
    if limit > 100 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "gui.maxrecentrepo must be between 0 and 100",
        ));
    }
    let output = background_command("git")
        .args([
            "config",
            "--global",
            "--replace-all",
            "gui.maxrecentrepo",
            &limit.to_string(),
        ])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not write gui.maxrecentrepo: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

fn restore_tabs_enabled() -> io::Result<bool> {
    let output = background_command("git")
        .args([
            "config",
            "--global",
            "--type=bool",
            "--get",
            "gui.restoretabs",
        ])
        .output()?;
    if output.status.code() == Some(1) {
        return Ok(true);
    }
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not read gui.restoretabs: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    match String::from_utf8_lossy(&output.stdout).trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        value => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Git returned invalid gui.restoretabs value '{value}'"),
        )),
    }
}

unsafe fn open_repository(window: Handle, app: &mut App) {
    if app.worker.is_some()
        || app.repository_receiver.is_some()
        || app.refresh_receiver.is_some()
        || app.diff_receiver.is_some()
    {
        set_text(app.status_text, "Wait for the current Git operation.");
        return;
    }
    let open_paths = app
        .repos
        .iter()
        .map(|repo| repo.repository.root().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let configured = match read_recent_repository_paths() {
        Ok(paths) => paths,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let limit = match read_recent_repository_limit() {
        Ok(limit) => limit,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let paths = merge_recent_repository_paths(&open_paths, &configured, limit);
    let path = match unsafe { choose_recent_repository(window, paths) } {
        Ok(Some(path)) => path,
        Ok(None) => return,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    unsafe { open_repository_path(window, app, path) };
}

unsafe fn open_repository_path(window: Handle, app: &mut App, path: PathBuf) {
    if let Some(index) = App::repository_index(&app.repos, &path) {
        unsafe {
            switch_repository(app, index);
            rebuild_repository_tabs(app);
            relayout(app);
            SetWindowTextW(
                window,
                wide(&main_window_title(app.repository.root())).as_ptr(),
            );
        }
        set_text(app.status_text, "Repository is already open.");
        return;
    }
    let (sender, receiver) = mpsc::channel();
    let window_address = window as usize;
    thread::spawn(move || {
        let result = Repository::open(&path);
        let _ = sender.send(RepositoryWorkerResult {
            results: vec![(path, result)],
        });
        unsafe { PostMessageW(window_address as Handle, WM_APP_REPOSITORY, 0, 0) };
    });
    app.repository_receiver = Some(receiver);
    set_text(app.status_text, "Opening repository...");
    unsafe { update_actions(app) };
}

unsafe fn repository_prompt(
    parent: Handle,
    cloning: bool,
) -> io::Result<Option<RepositoryPromptOperation>> {
    let prompt = Box::new(RefCell::new(RepositoryPrompt {
        source: null_mut(),
        destination: null_mut(),
        clone_mode: null_mut(),
        recursive: null_mut(),
        cloning,
        done: false,
        operation: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustRepositoryPrompt");
    let title = wide(if cloning {
        "Clone Repository"
    } else {
        "Create Repository"
    });
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            320,
            160,
            760,
            if cloning { 340 } else { 230 },
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<RepositoryPrompt>)
                .cast_mut()
                .cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        let mut top = 18;
        if cloning {
            unsafe {
                create_control(
                    window,
                    "STATIC",
                    "Source URL or local repository",
                    WS_CHILD | WS_VISIBLE,
                    18,
                    top,
                    610,
                    40,
                    instance,
                    0,
                )
            };
            unsafe {
                create_control(
                    window,
                    "BUTTON",
                    "Browse...",
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                    638,
                    top + 28,
                    80,
                    30,
                    instance,
                    REPOSITORY_BROWSE_SOURCE,
                )
            };
            state.source = unsafe {
                create_control(
                    window,
                    "EDIT",
                    "",
                    WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                    18,
                    top + 28,
                    610,
                    30,
                    instance,
                    REPOSITORY_SOURCE,
                )
            };
            unsafe {
                create_control(
                    window,
                    "BUTTON",
                    "Browse...",
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                    638,
                    top + 28,
                    80,
                    30,
                    instance,
                    REPOSITORY_BROWSE_DESTINATION,
                )
            };
            top += 70;
        }
        unsafe {
            create_control(
                window,
                "STATIC",
                "Absolute destination directory",
                WS_CHILD | WS_VISIBLE,
                18,
                top,
                700,
                24,
                instance,
                0,
            )
        };
        state.destination = unsafe {
            create_control(
                window,
                "EDIT",
                "",
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                18,
                top + 28,
                700,
                48,
                instance,
                REPOSITORY_DESTINATION,
            )
        };
        top += 72;
        if cloning {
            state.clone_mode = unsafe {
                create_control(
                    window,
                    "COMBOBOX",
                    "",
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWNLIST,
                    18,
                    top,
                    420,
                    120,
                    instance,
                    REPOSITORY_CLONE_MODE,
                )
            };
            for label in [
                "Standard (local hardlinks when possible)",
                "Full Copy (independent backup, slower)",
                "Shared (depends on the local source objects)",
            ] {
                let label = wide(label);
                unsafe { SendMessageW(state.clone_mode, CB_ADDSTRING, 0, label.as_ptr() as isize) };
            }
            unsafe { SendMessageW(state.clone_mode, CB_SETCURSEL, 0, 0) };
            state.recursive = unsafe {
                create_control(
                    window,
                    "BUTTON",
                    "Clone submodules recursively",
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                    456,
                    top,
                    260,
                    30,
                    instance,
                    REPOSITORY_RECURSIVE,
                )
            };
            unsafe {
                SendMessageW(
                    state.recursive,
                    BM_SETCHECK,
                    usize::try_from(BST_CHECKED).unwrap(),
                    0,
                )
            };
            top += 54;
        }
        unsafe {
            create_control(
                window,
                "BUTTON",
                if cloning { "Clone" } else { "Create" },
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | 0x0001,
                490,
                top,
                108,
                32,
                instance,
                REPOSITORY_OK,
            );
            create_control(
                window,
                "BUTTON",
                "Cancel",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                610,
                top,
                108,
                32,
                instance,
                REPOSITORY_CANCEL,
            );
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
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().operation.take())
}

unsafe fn start_repository_operation(app: &mut App, cloning: bool) {
    if app.worker.is_some()
        || app.repository_receiver.is_some()
        || app.refresh_receiver.is_some()
        || app.diff_receiver.is_some()
    {
        set_text(app.status_text, "Wait for the current Git operation.");
        return;
    }
    let parent = unsafe { GetParent(app.staged_list) };
    let operation = match unsafe { repository_prompt(parent, cloning) } {
        Ok(Some(operation)) => operation,
        Ok(None) => return,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let (sender, receiver) = mpsc::channel();
    let window = parent as usize;
    thread::spawn(move || {
        let _ = sender.send(run_repository_operation(operation));
        unsafe { PostMessageW(window as Handle, WM_APP_REPOSITORY, 0, 0) };
    });
    app.repository_receiver = Some(receiver);
    set_text(
        app.status_text,
        if cloning {
            "Cloning repository..."
        } else {
            "Creating repository..."
        },
    );
    unsafe { update_actions(app) };
}

unsafe fn start_repository_chooser(app: &mut App) {
    if app.worker.is_some() || app.repository_receiver.is_some() {
        set_text(app.status_text, "Wait for the current Git operation.");
        return;
    }
    let parent = unsafe { GetParent(app.staged_list) };
    let open_paths = app
        .repos
        .iter()
        .map(|repo| repo.repository.root().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let configured = match read_recent_repository_paths() {
        Ok(paths) => paths,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let limit = match read_recent_repository_limit() {
        Ok(limit) => limit,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let paths = merge_recent_repository_paths(&open_paths, &configured, limit);
    let selected = match unsafe { choose_repositories(parent, paths) } {
        Ok(Some(paths)) => paths,
        Ok(None) => return,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    unsafe { start_repository_paths(app, selected) };
}

unsafe fn open_recent_repository_dialog(window: Handle, app: &mut App) {
    let open_paths = app
        .repos
        .iter()
        .map(|repo| repo.repository.root().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let configured = match read_recent_repository_paths() {
        Ok(paths) => paths,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let limit = match read_recent_repository_limit() {
        Ok(limit) => limit,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let pinned = match read_pinned_repository_paths() {
        Ok(paths) => paths,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let paths = pinned_and_recent_repository_paths(&pinned, &open_paths, &configured, limit);
    if paths.is_empty() {
        set_text(app.status_text, "No recent repositories are available.");
        return;
    }
    app.recent_repositories = paths.clone();
    let selected = match unsafe { choose_recent_repository(window, paths) } {
        Ok(Some(path)) => path,
        Ok(None) => return,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    unsafe { start_repository_paths(app, vec![selected]) };
}

unsafe fn start_repository_paths(app: &mut App, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let mut pending = Vec::new();
    let mut existing = None;
    for path in paths {
        let path_text = path.to_string_lossy();
        if let Some(index) = app.repos.iter().position(|repo| {
            same_recent_repository_path(&path_text, &repo.repository.root().to_string_lossy())
        }) {
            existing = Some(index);
        } else {
            pending.push(path);
        }
    }
    if pending.is_empty() {
        if let Some(index) = existing {
            unsafe { switch_repository(app, index) };
            unsafe { rebuild_repository_tabs(app) };
            unsafe { update_actions(app) };
            unsafe { relayout(app) };
            let window = unsafe { GetParent(app.staged_list) };
            unsafe {
                SetWindowTextW(
                    window,
                    wide(&main_window_title(app.repository.root())).as_ptr(),
                )
            };
            persist_win32_session(app);
            set_text(app.status_text, "Switched to recent repository.");
        }
        return;
    }
    if app.worker.is_some() || app.repository_receiver.is_some() {
        set_text(app.status_text, "Wait for the current Git operation.");
        return;
    }
    if app.refresh_receiver.is_some() || app.diff_receiver.is_some() {
        app.refresh_generation = app.refresh_generation.wrapping_add(1);
        app.refresh_receiver = None;
        app.refresh_pending = 0;
        app.refresh_total = 0;
        app.diff_generation = app.diff_generation.wrapping_add(1);
        app.diff_receiver = None;
    }
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.staged_list) as usize };
    thread::spawn(move || {
        let results = pending
            .into_iter()
            .map(|path| {
                let result = Repository::open(&path);
                (path, result)
            })
            .collect();
        let _ = sender.send(RepositoryWorkerResult { results });
        unsafe { PostMessageW(window as Handle, WM_APP_REPOSITORY, 0, 0) };
    });
    app.repository_receiver = Some(receiver);
    set_text(app.status_text, "Opening repository...");
    unsafe { update_actions(app) };
}

unsafe fn show_worktrees(app: &mut App) {
    if app.worker.is_some() || app.repository_receiver.is_some() {
        set_text(app.status_text, "Wait for the current Git operation.");
        return;
    }
    let worktrees = match app.repository.worktrees() {
        Ok(worktrees) => worktrees,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let parent = unsafe { GetParent(app.staged_list) };
    let selected =
        match unsafe { worktree_prompt(parent, worktrees, app.repository.root().to_path_buf()) } {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                set_text(app.status_text, &error.to_string());
                return;
            }
        };
    unsafe { open_worktree_tab(app, &selected) };
}

unsafe fn open_worktree_tab(app: &mut App, selected: &std::path::Path) {
    if app.worker.is_some() || app.repository_receiver.is_some() {
        set_text(app.status_text, "Wait for the current Git operation.");
        return;
    }
    match app.repository.open_worktree(selected) {
        Ok(repository) => {
            let root = repository.root().to_string_lossy().into_owned();
            app.recent_repositories
                .retain(|existing| !same_recent_repository_path(existing, &root));
            app.recent_repositories.push(root);
            let index = app.add_repository(repository);
            unsafe {
                rebuild_repository_tabs(app);
                relayout(app);
                switch_repository(app, index);
            }
            persist_win32_session(app);
        }
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn worktree_prompt(
    parent: Handle,
    worktrees: Vec<WorktreeInfo>,
    current: PathBuf,
) -> io::Result<Option<PathBuf>> {
    let prompt = Box::new(RefCell::new(WorktreePrompt {
        list: null_mut(),
        worktrees,
        current,
        done: false,
        selected: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustWorktreePrompt");
    let title = wide("Repository Worktrees");
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            280,
            160,
            780,
            440,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<WorktreePrompt>)
                .cast_mut()
                .cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        unsafe {
            create_control(
                window,
                "STATIC",
                "Select a linked worktree to open as a repository tab.",
                WS_CHILD | WS_VISIBLE,
                16,
                12,
                730,
                28,
                instance,
                0,
            )
        };
        state.list = unsafe {
            create_control(
                window,
                "LISTBOX",
                "",
                WS_CHILD
                    | WS_VISIBLE
                    | WS_BORDER
                    | WS_VSCROLL
                    | WS_HSCROLL
                    | WS_TABSTOP
                    | LBS_NOTIFY
                    | LBS_EXTENDEDSEL
                    | LBS_NOINTEGRALHEIGHT,
                16,
                48,
                730,
                286,
                instance,
                WORKTREE_LIST,
            )
        };
        for worktree in &state.worktrees {
            let branch = worktree.branch.as_deref().unwrap_or(if worktree.detached {
                "detached HEAD"
            } else {
                "bare"
            });
            let mut label = format!("{}  [{branch}]", worktree.path.display());
            if worktree.locked {
                label.push_str("  (locked)");
                if let Some(reason) = &worktree.lock_reason {
                    label.push_str(&format!(": {reason}"));
                }
            }
            if worktree.prunable {
                label.push_str("  (prunable)");
            }
            let label = wide(&label);
            unsafe { SendMessageW(state.list, LB_ADDSTRING, 0, label.as_ptr() as isize) };
        }
        unsafe {
            create_control(
                window,
                "BUTTON",
                "Open as Tab",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | 0x0001,
                500,
                350,
                112,
                32,
                instance,
                WORKTREE_OPEN,
            );
            create_control(
                window,
                "BUTTON",
                "Close",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                624,
                350,
                112,
                32,
                instance,
                WORKTREE_CLOSE,
            );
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
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().selected.take())
}

unsafe fn open_selected_submodule(app: &mut App) {
    if app.worker.is_some()
        || app.repository_receiver.is_some()
        || app.refresh_receiver.is_some()
        || app.diff_receiver.is_some()
    {
        set_text(app.status_text, "Wait for the current Git operation.");
        return;
    }
    let Some(path) = app
        .selected_file
        .as_ref()
        .and_then(|selection| {
            app.statuses
                .iter()
                .find(|status| status.path == selection.path)
        })
        .filter(|status| status.is_submodule)
        .map(|status| status.path.clone())
    else {
        set_text(app.status_text, "Select an initialized submodule first.");
        return;
    };
    let parent_root = app.repository.root().to_path_buf();
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.staged_list) as usize };
    thread::spawn(move || {
        let result =
            Repository::open(parent_root).and_then(|repository| repository.open_submodule(&path));
        let _ = sender.send(RepositoryWorkerResult {
            results: vec![(path, result)],
        });
        unsafe { PostMessageW(window as Handle, WM_APP_REPOSITORY, 0, 0) };
    });
    app.repository_receiver = Some(receiver);
    set_text(app.status_text, "Opening submodule...");
    unsafe { update_actions(app) };
}

unsafe fn toggle_selected_submodule(app: &mut App) {
    let Some(path) = app
        .selected_file
        .as_ref()
        .and_then(|selection| {
            app.statuses
                .iter()
                .find(|status| status.path == selection.path && status.is_submodule)
        })
        .map(|status| status.path.clone())
    else {
        set_text(app.status_text, "Select a submodule first.");
        return;
    };
    if app.expanded_submodules.remove(&path).is_some() {
        unsafe { rebuild_file_lists(app) };
        set_text(app.status_text, "Collapsed nested submodule changes.");
        return;
    }
    unsafe { start_local_mutation(app, LocalMutation::LoadSubmoduleStatus(path)) };
}

unsafe fn close_repository(window: Handle, app: &mut App) {
    unsafe { close_repository_at(window, app, app.active_repo) };
}

unsafe fn close_repository_at(window: Handle, app: &mut App, closing: usize) {
    if app.repos.len() <= 1 {
        set_text(app.status_text, "The last repository tab cannot be closed.");
        return;
    }
    if app.worker.is_some() || app.repository_receiver.is_some() || closing >= app.repos.len() {
        set_text(app.status_text, "Wait for the current Git operation.");
        return;
    }
    if app.refresh_receiver.is_some() || app.diff_receiver.is_some() {
        app.refresh_generation = app.refresh_generation.wrapping_add(1);
        app.refresh_receiver = None;
        app.refresh_pending = 0;
        app.refresh_total = 0;
        app.diff_generation = app.diff_generation.wrapping_add(1);
        app.diff_receiver = None;
    }
    if closing == app.active_repo
        && let Some(draft) = app.repos.get_mut(closing)
    {
        draft.commit_draft = get_text(app.commit_message);
        draft.amend_draft =
            unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;
        let neighbor = if closing + 1 < app.repos.len() {
            closing + 1
        } else {
            closing.saturating_sub(1)
        };
        if !unsafe { switch_repository(app, neighbor) } {
            set_text(
                app.status_text,
                "Could not activate the next repository tab.",
            );
            return;
        }
    }
    let removed = app.repos.remove(closing);
    app.repository_order
        .retain(|path| path != removed.repository.root());
    app.active_repo = active_repository_after_close(app.active_repo, closing, app.repos.len());
    let draft = app.repo().commit_draft.clone();
    let amend = app.repo().amend_draft;
    unsafe {
        set_multiline_text(app.commit_message, &draft);
        style_commit_message(app);
        SendMessageW(app.amend_check, BM_SETCHECK, usize::from(amend), 0);
        clear_repository_controls(app);
        rebuild_repository_tabs(app);
        relayout(app);
        refresh(app);
        let title = wide(&main_window_title(app.repository.root()));
        SetWindowTextW(window, title.as_ptr());
    }
    persist_win32_session(app);
}

fn active_repository_after_close(active: usize, closing: usize, remaining: usize) -> usize {
    if closing < active {
        active - 1
    } else if closing == active {
        closing.min(remaining.saturating_sub(1))
    } else {
        active.min(remaining.saturating_sub(1))
    }
}

unsafe fn cycle_repository(app: &mut App, next: bool) {
    if app.repos.len() < 2 {
        return;
    }
    if app.worker.is_some()
        || app.repository_receiver.is_some()
        || app.refresh_receiver.is_some()
        || app.diff_receiver.is_some()
    {
        set_text(app.status_text, "Wait for the current Git operation.");
        return;
    }
    let index = if next {
        (app.active_repo + 1) % app.repos.len()
    } else {
        (app.active_repo + app.repos.len() - 1) % app.repos.len()
    };
    if unsafe { switch_repository(app, index) } {
        const TCM_SETCURSEL: u32 = 0x130c;
        let displayed_index = repository_display_indices(app)
            .iter()
            .position(|candidate| *candidate == index)
            .unwrap_or(0);
        unsafe {
            SendMessageW(app.repository_tabs, TCM_SETCURSEL, displayed_index, 0);
            let title = wide(&main_window_title(app.repository.root()));
            let window = GetParent(app.staged_list);
            SetWindowTextW(window, title.as_ptr());
        }
    }
}

fn reorder_repository(repos: &mut [Win32RepoState], active: usize, target: usize) -> Option<usize> {
    if active >= repos.len() || target >= repos.len() || active == target {
        return None;
    }
    if active < target {
        repos[active..=target].rotate_left(1);
    } else {
        repos[target..=active].rotate_right(1);
    }
    Some(target)
}

unsafe fn move_active_repository(app: &mut App, left: bool) {
    if app.group_by_story {
        set_text(
            app.status_text,
            "Disable story grouping before reordering tabs.",
        );
        return;
    }
    if app.group_by_repository {
        set_text(
            app.status_text,
            "Disable repository grouping before reordering tabs.",
        );
        return;
    }
    if app.repos.len() < 2
        || app.worker.is_some()
        || app.repository_receiver.is_some()
        || app.refresh_receiver.is_some()
        || app.diff_receiver.is_some()
    {
        set_text(app.status_text, "Wait for the current Git operation.");
        return;
    }
    app.repo_mut().commit_draft = get_text(app.commit_message);
    app.repo_mut().amend_draft =
        unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;
    let target = if left {
        app.active_repo.checked_sub(1)
    } else {
        (app.active_repo + 1 < app.repos.len()).then_some(app.active_repo + 1)
    };
    let Some(target) = target else {
        return;
    };
    if let Some(index) = reorder_repository(&mut app.repos, app.active_repo, target) {
        app.active_repo = index;
        if !app.group_by_story && !app.group_by_repository {
            app.repository_order = app
                .repos
                .iter()
                .map(|repo| repo.repository.root().to_path_buf())
                .collect();
        }
        unsafe { rebuild_repository_tabs(app) };
        unsafe { update_actions(app) };
        persist_win32_session(app);
        set_text(
            app.status_text,
            if left {
                "Moved repository tab left."
            } else {
                "Moved repository tab right."
            },
        );
    }
}

impl App {
    fn repo(&self) -> &Win32RepoState {
        &self.repos[self.active_repo]
    }

    fn repo_mut(&mut self) -> &mut Win32RepoState {
        &mut self.repos[self.active_repo]
    }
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
    Create {
        name: String,
        tracking_start: Option<String>,
    },
    Delete(String),
}

#[derive(Clone, Debug)]
enum LocalMutation {
    Stage(PathBuf),
    Unstage(PathBuf),
    StageSelected(Vec<PathBuf>),
    UnstageSelected(Vec<PathBuf>),
    StageAll,
    UnstageAll,
    StageHunk {
        path: PathBuf,
        hunk_index: usize,
        expected_patch: String,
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
        expected_patch: String,
        options: DiffOptions,
    },
    RevertLines {
        path: PathBuf,
        changes: Vec<(usize, String)>,
        options: DiffOptions,
    },
    UndoRevert(RevertUndo),
    Discard(PathBuf),
    DiscardSelected(Vec<PathBuf>),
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
    CheckSpelling(String),
    PrepareAmend(String),
    LeaveAmend(String),
    LoadSubmoduleStatus(PathBuf),
    SaveOptions {
        options: GuiBehaviorOptions,
        global: bool,
        max_recent_repositories: Option<usize>,
        fonts: Option<(GuiFont, GuiFont)>,
    },
}

enum WorkerCompletion {
    Revert(RevertUndo),
    UndoRevert,
    Commit,
    ReapplyFonts,
    Output(String),
    Spelling(String, Vec<SpellCheckIssue>),
    Amend(String, bool),
    SubmoduleStatus(PathBuf, Vec<FileStatus>),
    AmendEntryFailed,
}

struct WorkerResult {
    result: io::Result<String>,
    refresh: bool,
    preview: Option<String>,
    completion: Option<WorkerCompletion>,
}

struct RepositoryWorkerResult {
    results: Vec<(PathBuf, io::Result<Repository>)>,
}

struct WorktreePrompt {
    list: Handle,
    worktrees: Vec<WorktreeInfo>,
    current: PathBuf,
    done: bool,
    selected: Option<PathBuf>,
}

enum RepositoryPromptOperation {
    Create(PathBuf),
    Clone {
        source: String,
        path: PathBuf,
        mode: CloneMode,
        recursive: bool,
    },
}

struct RepositoryPrompt {
    source: Handle,
    destination: Handle,
    clone_mode: Handle,
    recursive: Handle,
    cloning: bool,
    done: bool,
    operation: Option<RepositoryPromptOperation>,
}

#[derive(Clone)]
struct SpellingChoice {
    issue: SpellCheckIssue,
    suggestion: Option<String>,
}

struct SpellingPrompt {
    list: Handle,
    choices: Vec<SpellingChoice>,
    done: bool,
    replacement: Option<(SpellCheckIssue, String)>,
}

struct RepositoryChooserPrompt {
    recent: Handle,
    path: Handle,
    paths: Vec<String>,
    single_select: bool,
    done: bool,
    selected: Option<Vec<PathBuf>>,
}

struct PinRepositoriesPrompt {
    list: Handle,
    paths: Vec<String>,
    done: bool,
    selected: Option<Vec<String>>,
}

struct RefreshResult {
    generation: u64,
    repository_index: usize,
    include_history: bool,
    result: io::Result<RefreshData>,
}

struct RefreshData {
    snapshot: RepositorySnapshot,
    branches: Vec<String>,
    remotes: Vec<String>,
    remote_branches: Vec<String>,
    commits: Option<Vec<CommitSummary>>,
    comment_prefix: String,
    amend_metadata: Option<LastCommitMetadata>,
    gui_options: Result<GuiBehaviorOptions, String>,
    tab_size: Result<u8, String>,
    tags: Result<Vec<String>, String>,
    ado_organization: Result<Option<String>, String>,
}

struct DiffWorkerResult {
    generation: u64,
    selection: Option<DiffSelection>,
    commit: Option<(String, String, String, String)>,
    result: io::Result<String>,
    uses_textconv: bool,
    encoding: &'static str,
}

struct StoryWorkerResult {
    generation: u64,
    repository_index: usize,
    story_id: String,
    organization: String,
    result: Result<StoryDetails, String>,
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
    match_tracking: Handle,
    restore_tabs: Handle,
    max_recent: Handle,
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
    max_recent_repositories: Option<usize>,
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
            match_tracking_branch: checked(self.match_tracking),
            restore_tabs: checked(self.restore_tabs),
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
            (self.match_tracking, options.match_tracking_branch),
            (self.restore_tabs, options.restore_tabs),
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
    blame_repository: Option<PathBuf>,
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
    repository_path: PathBuf,
    repository_root: PathBuf,
    committed: Option<TreeFile>,
    is_submodule: bool,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDpiForWindow(window: Handle) -> u32;
    fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
    fn SetWindowsHookExW(
        kind: i32,
        procedure: Option<unsafe extern "system" fn(i32, usize, isize) -> isize>,
        module: Handle,
        thread: u32,
    ) -> Handle;
    fn UnhookWindowsHookEx(hook: Handle) -> i32;
    fn CallNextHookEx(hook: Handle, code: i32, wparam: usize, lparam: isize) -> isize;
    fn WindowFromPoint(point: Point) -> Handle;
    fn GetMenuItemRect(window: Handle, menu: Handle, item: u32, rect: *mut Rect) -> i32;
    fn TabbedTextOutW(
        dc: Handle,
        x: i32,
        y: i32,
        text: *const u16,
        length: i32,
        tab_count: i32,
        tab_stops: *const i32,
        tab_origin: i32,
    ) -> i32;
    fn GetTabbedTextExtentW(
        dc: Handle,
        text: *const u16,
        length: i32,
        tab_count: i32,
        tab_stops: *const i32,
    ) -> u32;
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
    fn SetFocus(window: Handle) -> Handle;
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
    fn SetWindowTextW(window: Handle, text: *const u16) -> i32;
    fn MoveWindow(window: Handle, x: i32, y: i32, width: i32, height: i32, repaint: i32) -> i32;
    fn PostMessageW(window: Handle, message: u32, wparam: usize, lparam: isize) -> i32;
    fn PostQuitMessage(exit_code: i32);
    fn RegisterClassW(window_class: *const WindowClassW) -> u16;
    fn SendMessageW(window: Handle, message: u32, wparam: usize, lparam: isize) -> isize;
    fn SetCapture(window: Handle) -> Handle;
    fn ReleaseCapture() -> i32;
    fn LoadCursorW(instance: Handle, cursor: *const u16) -> Handle;
    fn LoadIconW(instance: Handle, icon_name: *const u16) -> Handle;
    fn SetCursor(cursor: Handle) -> Handle;
    fn SetWindowLongPtrW(window: Handle, index: i32, value: isize) -> isize;
    fn ShowWindow(window: Handle, command: i32) -> i32;
    fn UpdateWindow(window: Handle) -> i32;
    fn TranslateMessage(message: *const Message) -> i32;
    fn GetSysColorBrush(index: i32) -> Handle;
    fn GetSysColor(index: i32) -> u32;
    fn FillRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn FrameRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn InvalidateRect(window: Handle, rect: *const Rect, erase: i32) -> i32;
    fn RedrawWindow(window: Handle, rect: *const Rect, region: Handle, flags: u32) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn ScreenToClient(window: Handle, point: *mut Point) -> i32;
    fn ClientToScreen(window: Handle, point: *mut Point) -> i32;
    fn TrackMouseEvent(event: *mut TrackMouseEvent) -> i32;
    fn SetTimer(window: Handle, id: usize, interval: u32, callback: *const c_void) -> usize;
    fn KillTimer(window: Handle, id: usize) -> i32;
    fn GetMessageTime() -> i32;
    fn GetDoubleClickTime() -> u32;
    fn DrawFocusRect(dc: Handle, rect: *const Rect) -> i32;
    fn GetScrollPos(window: Handle, bar: i32) -> i32;
    fn OpenClipboard(window: Handle) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, memory: Handle) -> Handle;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(filename: *const u16) -> Handle;
    fn GetCurrentThreadId() -> u32;
    fn GlobalAlloc(flags: u32, bytes: usize) -> Handle;
    fn GlobalLock(memory: Handle) -> *mut c_void;
    fn GlobalUnlock(memory: Handle) -> i32;
    fn GlobalFree(memory: Handle) -> Handle;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHBrowseForFolderW(info: *mut BrowseInfoW) -> Handle;
    fn SHGetPathFromIDListW(item: Handle, path: *mut u16) -> i32;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(memory: Handle);
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
    fn CoCreateInstance(
        class: *const Guid,
        outer: *mut c_void,
        context: u32,
        interface: *const Guid,
        object: *mut *mut c_void,
    ) -> i32;
}

#[link(name = "oleaut32")]
unsafe extern "system" {
    fn SysAllocStringLen(text: *const u16, length: u32) -> *mut u16;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn Polygon(dc: Handle, points: *const Point, count: i32) -> i32;
    fn CreatePen(style: i32, width: i32, color: u32) -> Handle;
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
    fn TextOutW(dc: Handle, x: i32, y: i32, text: *const u16, length: i32) -> i32;
    fn DrawTextW(dc: Handle, text: *const u16, length: i32, rect: *mut Rect, format: u32) -> i32;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn SetTextColor(dc: Handle, color: u32) -> u32;
}

pub fn show_error(message: &str) {
    let message = wide(message);
    let caption = wide("Git GUI Rust");
    unsafe { MessageBoxW(null_mut(), message.as_ptr(), caption.as_ptr(), 0x0010) };
}

#[derive(Debug, Eq, PartialEq)]
pub struct RunOptions {
    repository_paths: Vec<PathBuf>,
    pub citool: bool,
    pub amend: bool,
}

pub fn parse_run_options(
    arguments: impl IntoIterator<Item = OsString>,
) -> Result<RunOptions, String> {
    let mut arguments = arguments.into_iter();
    let Some(first) = arguments.next() else {
        return Ok(RunOptions {
            repository_paths: Vec::new(),
            citool: false,
            amend: false,
        });
    };
    if first.as_os_str() != OsStr::new("citool") {
        let paths = std::iter::once(first)
            .chain(arguments)
            .map(PathBuf::from)
            .collect();
        return Ok(RunOptions {
            repository_paths: paths,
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
        repository_paths: path.into_iter().collect(),
        citool: true,
        amend,
    })
}

pub fn run(options: RunOptions) -> io::Result<bool> {
    const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 as *mut c_void);
    }
    let mut saved_active = None;
    let mut saved_tabs = Vec::new();
    let mut saved_group_by_story = false;
    let mut saved_collapsed_stories = Vec::new();
    let mut saved_group_by_repository = false;
    let mut saved_tab_grouping = None;
    let mut saved_collapsed_repositories = Vec::new();
    let mut saved_diff_side_by_side = false;
    let mut saved_diff_renderer = DiffRenderer::Auto;
    let mut session_warning = None;
    let mut restored_paths = Vec::new();
    if !options.citool && restore_tabs_enabled().unwrap_or(true) {
        let session_path = default_win32_session_file();
        match session_path.as_ref().map(read_win32_session).transpose() {
            Ok(Some(Some(session))) => {
                saved_active = Some(session.active_repository.clone());
                saved_tabs = session.tabs;
                saved_group_by_story = session.group_by_story;
                saved_collapsed_stories = session.collapsed_stories;
                saved_group_by_repository = session.group_by_repository;
                saved_tab_grouping = session.tab_grouping;
                saved_collapsed_repositories = session.collapsed_repositories;
                saved_diff_side_by_side = session.diff_side_by_side;
                saved_diff_renderer = session.diff_renderer;
                restored_paths = session
                    .repositories
                    .into_iter()
                    .map(PathBuf::from)
                    .collect();
            }
            Ok(Some(None)) | Ok(None) => {}
            Err(error) => {
                session_warning = Some(format!(
                    "Could not restore Win32 session; opened the current repository instead: {error}"
                ));
            }
        }
    }
    match read_global_diff_renderer() {
        Ok(Some(renderer)) => saved_diff_renderer = renderer,
        Ok(None) => {}
        Err(error) => {
            session_warning = session_warning.or_else(|| {
                Some(format!(
                    "Could not load the diff renderer setting: {error}; using {}.",
                    saved_diff_renderer.label()
                ))
            });
        }
    }
    let requested_paths = if options.repository_paths.is_empty() {
        if options.citool || restored_paths.is_empty() {
            vec![std::env::current_dir()?]
        } else {
            Vec::new()
        }
    } else {
        options.repository_paths.clone()
    };
    let mut repositories = restored_paths
        .into_iter()
        .filter_map(|path| Repository::open(path).ok())
        .collect::<Vec<_>>();
    for path in requested_paths {
        let repository = Repository::open(path)?;
        if let Some(index) = repositories.iter().position(|existing| {
            same_recent_repository_path(
                &existing.root().to_string_lossy(),
                &repository.root().to_string_lossy(),
            )
        }) {
            let existing = repositories.remove(index);
            repositories.push(existing);
        } else {
            repositories.push(repository);
        }
    }
    if !options.repository_paths.is_empty() {
        saved_active = repositories
            .last()
            .map(|repository| repository.root().to_string_lossy().into_owned());
    }
    if repositories.is_empty() {
        match Repository::open(std::env::current_dir()?) {
            Ok(repository) => repositories.push(repository),
            Err(error) => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "No saved repository could be opened, and the current directory is not a repository: {error}"
                    ),
                ));
            }
        }
        session_warning = session_warning.or_else(|| {
            Some(
                "No saved repository was available; opened the current repository instead."
                    .to_owned(),
            )
        });
    }
    let mut app = App {
        repos: Vec::new(),
        repository_order: Vec::new(),
        collapsed_stories: std::collections::HashSet::new(),
        collapsed_repositories: std::collections::HashSet::new(),
        last_diagnostic: None,
        active_repo: 0,
        repository_tabs: null_mut(),
        repository_tab_drag: None,
        recent_menu: null_mut(),
        recent_repositories: Vec::new(),
        tool_menu: null_mut(),
        staged_label: null_mut(),
        staged_list: null_mut(),
        unstaged_label: null_mut(),
        unstaged_list: null_mut(),
        branch_list: null_mut(),
        branch_name: null_mut(),
        history_label: null_mut(),
        history_list: null_mut(),
        diff_view: null_mut(),
        virtual_diff: null_mut(),
        virtual_diff_active: false,
        virtual_diff_lines: Vec::new(),
        virtual_diff_search_active: None,
        virtual_diff_text_selection: None,
        virtual_diff_pending_mouse: None,
        virtual_diff_drag_point: None,
        virtual_diff_last_double_click: None,
        diff_tooltip: null_mut(),
        diff_tooltip_line: None,
        status_text: null_mut(),
        commit_message: null_mut(),
        commit_message_columns: 75,
        amend_check: null_mut(),
        window_was_focused: false,
        saved_focus: null_mut(),
        window_focused: None,
        worker: None,
        worker_token: None,
        worker_cancellable: false,
        repository_receiver: None,
        refresh_receiver: None,
        refresh_generation: 0,
        refresh_pending: 0,
        refresh_total: 0,
        diff_receiver: None,
        diff_generation: 0,
        diff_is_binary: false,
        diff_uses_textconv: false,
        diff_legacy_encoding: None,
        diff_restore_position: None,
        virtual_diff_restore: None,
        diff_source: String::new(),
        full_diff_source: String::new(),
        diff_display_lines: Vec::new(),
        diff_side_by_side: saved_diff_side_by_side,
        diff_renderer: saved_diff_renderer,
        diff_gutter_lines: Vec::new(),
        story_receiver: None,
        story_generation: 0,
        show_story_details_after_load: false,
        group_by_story: false,
        group_by_repository: false,
        pane_geometry: None,
        autosize_file_lists: true,
        file_column_pinned: false,
        file_list_split_pinned: false,
        pane_drag: None,
        pane_bounds: None,
        fonts: None,
        citool: options.citool,
        citool_amend: options.amend,
        citool_committed: false,
        session_file: if options.citool {
            None
        } else {
            default_win32_session_file()
        },
        startup_warning: session_warning,
    };
    let active_repo = repositories
        .into_iter()
        .map(|repository| app.add_repository(repository))
        .last()
        .unwrap_or(0);
    for tab in saved_tabs {
        if let Some(index) = app
            .repos
            .iter()
            .position(|repo| repo.repository.root().to_string_lossy() == tab.repository)
        {
            app.repos[index].commit_draft = tab.commit_draft;
            app.repos[index].amend_draft = tab.amend_draft;
            app.repos[index].new_commit_draft = tab.new_commit_draft;
            app.repos[index].story_override = tab.story_override;
            app.repos[index].current_head = tab.current_branch;
        }
    }
    app.group_by_story = saved_tab_grouping.as_deref() == Some("story")
        || (saved_tab_grouping.is_none() && saved_group_by_story);
    app.collapsed_stories = saved_collapsed_stories.into_iter().collect();
    app.group_by_repository = match saved_tab_grouping.as_deref() {
        Some("repository") => true,
        Some("story" | "none") => false,
        Some(_) => true,
        None => !saved_group_by_story && !saved_group_by_repository || saved_group_by_repository,
    };
    app.collapsed_repositories = saved_collapsed_repositories
        .into_iter()
        .map(PathBuf::from)
        .collect();
    sort_repository_tabs(&mut app);
    let active_repo = saved_active
        .and_then(|active| {
            app.repos
                .iter()
                .position(|repo| repo.repository.root().to_string_lossy() == active)
        })
        .unwrap_or(active_repo);
    app.activate_repository(active_repo);
    let app = Box::new(RefCell::new(app));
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
            style: 0x0001 | 0x0002 | 0x0008,
            window_proc: Some(window_proc),
            class_extra: 0,
            window_extra: 0,
            instance,
            icon: LoadIconW(instance, std::ptr::without_provenance(1)),
            cursor: null_mut(),
            background: GetSysColorBrush(15),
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
        register_repository_prompt_class(instance)?;
        register_spelling_prompt_class(instance)?;
        register_repository_chooser_prompt_class(instance)?;
        register_pin_repositories_prompt_class(instance)?;
        register_worktree_prompt_class(instance)?;
        register_diagnostic_prompt_class(instance)?;

        let title = wide(&main_window_title(app.borrow().repository.root()));
        let window = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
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
        if let Some(geometry) = saved_geometry {
            let monitor = MonitorFromWindow(window, 2);
            let mut info = MonitorInfo {
                size: std::mem::size_of::<MonitorInfo>() as u32,
                monitor: Rect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                work: Rect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                },
                flags: 0,
            };
            if !monitor.is_null() && GetMonitorInfoW(monitor, &mut info) != 0 {
                let geometry = clamp_main_window_geometry(geometry, info.work);
                SetWindowPos(
                    window,
                    null_mut(),
                    geometry.x,
                    geometry.y,
                    geometry.width,
                    geometry.height,
                    0,
                );
            }
        }

        ShowWindow(window, if saved_maximized { 3 } else { SW_SHOW });
        UpdateWindow(window);
        if let Ok(state) = app.try_borrow() {
            for id in [
                ID_STAGED_LABEL,
                ID_UNSTAGED_LABEL,
                ID_DIFF_HEADER_STATUS,
                ID_DIFF_HEADER_FILE,
                ID_DIFF_HEADER_PATH,
            ] {
                let control = control_by_id(&state, id);
                if !control.is_null() {
                    InvalidateRect(control, null(), 1);
                    UpdateWindow(control);
                }
            }
        }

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
            // Alt+digit arrives as WM_SYSKEYDOWN, never as WM_KEYDOWN.
            if let Some(target) = alt_focus_shortcut(message.message, message.wparam) {
                let root = root_window(message.window);
                let app = if root.is_null() {
                    null_mut()
                } else {
                    GetWindowLongPtrW(root, GWLP_USERDATA) as *mut RefCell<App>
                };
                if !app.is_null()
                    && let Ok(mut state) = (&*app).try_borrow_mut()
                {
                    focus_main_control(&mut state, target);
                    continue;
                }
            }
            if message.message == WM_KEYDOWN {
                let root = root_window(message.window);
                if !root.is_null() {
                    let app = GetWindowLongPtrW(root, GWLP_USERDATA) as *mut RefCell<App>;
                    if !app.is_null()
                        && let Ok(mut state) = (&*app).try_borrow_mut()
                    {
                        if let Some(command) = win32_shortcut_command(
                            message.wparam,
                            GetKeyState(VK_CONTROL) < 0,
                            GetKeyState(VK_SHIFT) < 0,
                        ) {
                            handle_shortcut(&mut state, command);
                            continue;
                        }
                        if message.wparam == VK_F7 {
                            search_diff(&mut state, GetKeyState(VK_SHIFT) < 0);
                            continue;
                        }
                        if GetKeyState(VK_CONTROL) >= 0
                            && matches!(message.wparam, VK_SPACE | VK_RETURN)
                            && handle_file_list_shortcut(&mut state, message.window)
                        {
                            continue;
                        }
                        if GetKeyState(VK_CONTROL) >= 0
                            && matches!(message.wparam, 0x26 | 0x28)
                            && handle_file_list_navigation(
                                &mut state,
                                message.window,
                                message.wparam == 0x26,
                            )
                        {
                            continue;
                        }
                    }
                }
            }
            if IsDialogMessageW(root_window(message.window), message) != 0 {
                continue;
            }
            if matches!(message.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                TranslateMessage(message);
            }
            DispatchMessageW(message);
        }

        Ok(!app.borrow().citool || app.borrow().citool_committed)
    }
}

fn win32_shortcut_command(key: usize, control: bool, shift: bool) -> Option<u16> {
    match (key, control, shift) {
        (VK_R, true, false) => Some(ID_REFRESH),
        (VK_S, true, false) => Some(ID_SIGN_OFF),
        (VK_RETURN, true, false) => Some(ID_COMMIT),
        (VK_F, true, false) => Some(ID_DIFF_SEARCH_COMMAND),
        (0x45, true, false) => Some(ID_AMEND_CHECK),
        (0x49, true, false) => Some(ID_STAGE_ALL),
        (0x4a, true, false) => Some(ID_DISCARD),
        (0x4d, true, false) => Some(ID_MERGE_BRANCH),
        (0x4f, true, false) => Some(ID_CHECKOUT_REVISION),
        (0x4f, true, true) => Some(ID_OPEN_RECENT_REPOSITORY),
        (0x50, true, false) => Some(ID_PUSH_DIALOG),
        (0x50, true, true) => Some(ID_CHOOSE_REPOSITORIES),
        (0x54, true, false) => Some(ID_STAGE),
        (0x55, true, false) => Some(ID_UNSTAGE),
        (0x41, true, false) => Some(ID_EDIT_SELECT_ALL),
        (0x43, true, false) => Some(ID_EDIT_COPY),
        (0x5a, true, false) => Some(ID_EDIT_UNDO),
        (0x59, true, false) => Some(ID_EDIT_REDO),
        (0xbd, true, false) => Some(ID_DIFF_CONTEXT_LESS),
        (0xbb, true, false) => Some(ID_DIFF_CONTEXT_MORE),
        (VK_F3, false, previous) => Some(if previous {
            ID_DIFF_PREVIOUS
        } else {
            ID_DIFF_NEXT
        }),
        (VK_F5, false, true) => Some(ID_RESCAN_ALL),
        (VK_F5, false, false) => Some(ID_REFRESH),
        (VK_TAB, true, true) => Some(ID_PREVIOUS_REPOSITORY),
        (VK_TAB, true, false) => Some(ID_NEXT_REPOSITORY),
        _ => None,
    }
}

fn file_list_shortcut_action(key: usize, control: bool, staged: bool) -> Option<bool> {
    if control || !matches!(key, VK_SPACE | VK_RETURN) {
        return None;
    }
    Some(!staged)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MainFocusTarget {
    Unstaged,
    Staged,
    Diff,
    Commit,
}

fn win32_focus_target(key: usize) -> Option<MainFocusTarget> {
    match key {
        0x31 => Some(MainFocusTarget::Unstaged),
        0x32 => Some(MainFocusTarget::Staged),
        0x33 => Some(MainFocusTarget::Diff),
        0x34 => Some(MainFocusTarget::Commit),
        _ => None,
    }
}

/// Alt+1..4 pane focus. Windows delivers Alt chords as `WM_SYSKEYDOWN`.
fn alt_focus_shortcut(message: u32, key: usize) -> Option<MainFocusTarget> {
    (message == WM_SYSKEYDOWN)
        .then(|| win32_focus_target(key))
        .flatten()
}

fn modal_message_is_escape(message: &Message) -> bool {
    message.message == WM_KEYDOWN && message.wparam == VK_ESCAPE
}

unsafe fn focus_main_control(app: &App, target: MainFocusTarget) {
    let control = match target {
        MainFocusTarget::Unstaged => app.unstaged_list,
        MainFocusTarget::Staged => app.staged_list,
        MainFocusTarget::Diff => {
            active_diff_control(app.diff_view, app.virtual_diff, app.virtual_diff_active)
        }
        MainFocusTarget::Commit => app.commit_message,
    };
    if !control.is_null() {
        unsafe { SetFocus(control) };
    }
}

fn active_diff_control(diff: Handle, virtual_diff: Handle, virtual_active: bool) -> Handle {
    if virtual_active { virtual_diff } else { diff }
}

fn partial_action_labels(
    staged: bool,
    selected_changes: usize,
) -> (&'static str, &'static str, &'static str) {
    let hunk = if staged {
        "Unstage Hunk From Commit"
    } else {
        "Stage Hunk For Commit"
    };
    let line = match (staged, selected_changes > 1) {
        (true, true) => "Unstage Lines From Commit",
        (true, false) => "Unstage Line From Commit",
        (false, true) => "Stage Lines For Commit",
        (false, false) => "Stage Line For Commit",
    };
    let revert = if selected_changes > 1 {
        "Revert Lines"
    } else {
        "Revert Line"
    };
    (hunk, line, revert)
}

unsafe fn handle_shortcut(app: &mut App, command: u16) {
    match command {
        ID_REFRESH => unsafe { refresh(app) },
        ID_RESCAN_ALL => unsafe { refresh_all(app) },
        ID_NEXT_REPOSITORY => unsafe { cycle_repository(app, true) },
        ID_PREVIOUS_REPOSITORY => unsafe { cycle_repository(app, false) },
        ID_SIGN_OFF => unsafe { sign_off(app) },
        ID_COMMIT => unsafe { commit_changes(app) },
        ID_DIFF_SEARCH_COMMAND => unsafe { prompt_diff_search(app) },
        ID_DIFF_NEXT => unsafe { navigate_diff_change(app, true) },
        ID_DIFF_PREVIOUS => unsafe { navigate_diff_change(app, false) },
        ID_DIFF_CONTEXT_LESS => unsafe { change_diff_context(app, false) },
        ID_DIFF_CONTEXT_MORE => unsafe { change_diff_context(app, true) },
        ID_STAGE => {
            let stage = app
                .selected_file
                .as_ref()
                .is_none_or(|selection| !selection.staged);
            unsafe { change_index(app, stage) };
        }
        ID_UNSTAGE => unsafe { change_index(app, false) },
        ID_STAGE_ALL => unsafe { stage_all(app) },
        ID_DISCARD => unsafe { discard_changes(app) },
        ID_CHECKOUT_REVISION => unsafe { show_checkout_revision(app) },
        ID_CHOOSE_REPOSITORIES => unsafe { start_repository_chooser(app) },
        ID_OPEN_RECENT_REPOSITORY => unsafe {
            open_recent_repository_dialog(GetParent(app.staged_list), app)
        },
        ID_MERGE_BRANCH => unsafe { merge_branch(app) },
        ID_PUSH_DIALOG => unsafe { show_push_dialog(app) },
        ID_AMEND_CHECK if unsafe { IsWindowEnabled(app.amend_check) } != 0 => {
            let checked =
                unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;
            unsafe { SendMessageW(app.amend_check, BM_SETCHECK, usize::from(!checked), 0) };
            unsafe { toggle_amend(app) };
        }
        ID_EDIT_UNDO | ID_EDIT_REDO | ID_EDIT_COPY | ID_EDIT_SELECT_ALL => unsafe {
            edit_focused_control(app, command)
        },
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

unsafe fn handle_file_list_navigation(app: &mut App, focused: Handle, up: bool) -> bool {
    let staged = if focused == app.staged_list {
        true
    } else if focused == app.unstaged_list {
        false
    } else {
        return false;
    };
    let count = if staged {
        app.staged_indices.len()
    } else {
        app.unstaged_indices.len()
    };
    if count == 0 {
        return true;
    }
    let current = unsafe { SendMessageW(focused, LB_GETCURSEL, 0, 0) };
    let next = navigated_list_index(current, count, up);
    unsafe {
        SendMessageW(focused, LB_SETCURSEL, next, 0);
        select_file(app, staged);
    }
    true
}

fn navigated_list_index(current: isize, count: usize, up: bool) -> usize {
    if count == 0 {
        return 0;
    }
    let current = usize::try_from(current).unwrap_or(if up { count } else { 0 });
    if up {
        current.saturating_sub(1)
    } else {
        (current + 1).min(count - 1)
    }
}

unsafe fn prompt_diff_search(app: &mut App) {
    let parent = unsafe { GetParent(app.diff_view) };
    app.window_focused = Some(true);
    app.window_was_focused = false;
    let value =
        unsafe { named_value_prompt(parent, Vec::new(), "Find in Diff", "Search text", "Find") };
    app.window_focused = Some(true);
    app.window_was_focused = true;
    match value {
        Ok(Some((_, query))) if !query.trim().is_empty() => {
            let is_new_query = !query.eq_ignore_ascii_case(&app.diff_search);
            app.diff_search = query;
            unsafe { search_diff_with_current(app, false, !is_new_query) };
        }
        Ok(_) => {}
        Err(error) => set_text(app.status_text, &error.to_string()),
    }
}

unsafe fn search_diff(app: &mut App, previous: bool) {
    unsafe { search_diff_with_current(app, previous, true) };
}

unsafe fn search_diff_with_current(app: &mut App, previous: bool, skip_current: bool) {
    if app.diff_search.is_empty() {
        set_text(app.status_text, "Press Ctrl+F to search the diff.");
        return;
    }
    if app.virtual_diff_active {
        let matches = virtual_diff_search_occurrences(&app.virtual_diff_lines, &app.diff_search);
        if matches.is_empty() {
            app.virtual_diff_search_active = None;
            unsafe { InvalidateRect(app.virtual_diff, null(), 1) };
            set_text(app.status_text, "No diff matches found.");
            return;
        }
        let current = unsafe { SendMessageW(app.virtual_diff, LB_GETCURSEL, 0, 0) }.max(0) as usize;
        let current_match = app
            .virtual_diff_search_active
            .filter(|active| matches.contains(active))
            .or_else(|| matches.iter().copied().find(|(row, _, _)| *row >= current));
        let index = if previous {
            matches
                .iter()
                .rposition(|candidate| {
                    if let Some(active) = current_match {
                        if skip_current {
                            *candidate < active
                        } else {
                            *candidate <= active
                        }
                    } else if skip_current {
                        candidate.0 < current
                    } else {
                        candidate.0 <= current
                    }
                })
                .unwrap_or(matches.len() - 1)
        } else {
            matches
                .iter()
                .position(|candidate| {
                    if let Some(active) = current_match {
                        if skip_current {
                            *candidate > active
                        } else {
                            *candidate >= active
                        }
                    } else if skip_current {
                        candidate.0 > current
                    } else {
                        candidate.0 >= current
                    }
                })
                .unwrap_or(0)
        };
        let active = matches[index];
        app.virtual_diff_search_active = Some(active);
        let line = active.0;
        unsafe {
            SendMessageW(app.virtual_diff, LB_SETSEL, 0, -1);
            SendMessageW(app.virtual_diff, LB_SETCURSEL, line, 0);
            SendMessageW(app.virtual_diff, LB_SETSEL, 1, line as isize);
            SendMessageW(app.virtual_diff, 0x0197, line.saturating_sub(2), 0);
            InvalidateRect(app.virtual_diff, null(), 1);
        }
        set_text(
            app.status_text,
            &format!("Diff match {} of {}.", index + 1, matches.len()),
        );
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
            .rposition(|(offset, _)| {
                if skip_current {
                    *offset < caret_bytes
                } else {
                    *offset <= caret_bytes
                }
            })
            .unwrap_or(matches.len() - 1)
    } else {
        matches
            .iter()
            .position(|(offset, _)| {
                if skip_current {
                    *offset > caret_bytes
                } else {
                    *offset >= caret_bytes
                }
            })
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

#[cfg(test)]
fn virtual_diff_search_matches(lines: &[VirtualDiffLine], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    lines
        .iter()
        .enumerate()
        .filter_map(|(line, value)| value.text.to_lowercase().contains(&query).then_some(line))
        .collect()
}

fn virtual_diff_line_match_ranges(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let folded_query = query.to_lowercase().chars().collect::<Vec<_>>();
    if folded_query.is_empty() {
        return Vec::new();
    }
    let mut folded = Vec::new();
    for (start, character) in text.char_indices() {
        let end = start + character.len_utf8();
        for lowercase in character.to_lowercase() {
            folded.push((lowercase, start, end));
        }
    }
    folded
        .windows(folded_query.len())
        .filter_map(|window| {
            window
                .iter()
                .map(|(character, _, _)| *character)
                .eq(folded_query.iter().copied())
                .then(|| window[0].1..window[window.len() - 1].2)
        })
        .collect()
}

fn virtual_diff_search_occurrences(
    lines: &[VirtualDiffLine],
    query: &str,
) -> Vec<(usize, usize, usize)> {
    lines
        .iter()
        .enumerate()
        .flat_map(|(row, line)| {
            virtual_diff_line_match_ranges(&line.text, query)
                .into_iter()
                .map(move |range| (row, range.start, range.end))
        })
        .collect()
}

unsafe fn toggle_diff_whole_file(app: &mut App) {
    app.diff_options.whole_file = !app.diff_options.whole_file;
    unsafe { relayout(app) };
    unsafe { show_selected_diff(app) };
    set_text(
        app.status_text,
        if app.diff_options.whole_file {
            "Showing the entire file in the diff."
        } else {
            "Showing diff hunks with configured context."
        },
    );
}

unsafe fn toggle_diff_side_by_side(app: &mut App) {
    app.diff_side_by_side = !app.diff_side_by_side;
    set_text(
        app.status_text,
        if app.diff_side_by_side {
            "Showing the diff side by side."
        } else {
            "Showing the unified diff."
        },
    );
    if !app.full_diff_source.is_empty() {
        let source = app.full_diff_source.clone();
        unsafe { set_diff_text(app, &source) };
    }
    persist_win32_session(app);
    unsafe { update_actions(app) };
}

unsafe fn cycle_diff_renderer(app: &mut App) {
    let renderer = app.diff_renderer.next();
    if let Err(error) = write_global_diff_renderer(renderer) {
        set_text(app.status_text, &error.to_string());
        return;
    }
    app.diff_renderer = renderer;
    let selection = unsafe { diff_renderer_selection(app) };
    if !app.full_diff_source.is_empty() {
        let source = app.full_diff_source.clone();
        unsafe { set_diff_text(app, &source) };
        if let Some(selection) = selection {
            unsafe { restore_diff_renderer_selection(app, selection) };
        }
    }
    persist_win32_session(app);
    unsafe { update_actions(app) };
    set_text(
        app.status_text,
        &format!("Diff renderer: {}.", app.diff_renderer.label()),
    );
}

unsafe fn diff_renderer_selection(app: &App) -> Option<DiffRendererSelection> {
    if app.virtual_diff_active {
        let row = unsafe { SendMessageW(app.virtual_diff, LB_GETCURSEL, 0, 0) }.max(0) as usize;
        let caret = app
            .virtual_diff_text_selection
            .map_or(VirtualTextPosition { row, byte: 0 }, |selection| {
                selection.caret
            });
        let anchor = app
            .virtual_diff_text_selection
            .map_or(caret, |selection| selection.anchor);
        return Some(DiffRendererSelection {
            anchor: diff_renderer_position(&app.virtual_diff_lines, anchor)?,
            caret: diff_renderer_position(&app.virtual_diff_lines, caret)?,
        });
    }
    const EM_GETSEL: u32 = 0x00b0;
    let (mut start, mut end) = (0u32, 0u32);
    unsafe {
        SendMessageW(
            app.diff_view,
            EM_GETSEL,
            (&mut start as *mut u32) as usize,
            (&mut end as *mut u32) as isize,
        )
    };
    Some(DiffRendererSelection {
        anchor: unsafe { rich_edit_renderer_position(app.diff_view, start as usize) },
        caret: unsafe { rich_edit_renderer_position(app.diff_view, end as usize) },
    })
}

fn diff_renderer_position(
    lines: &[VirtualDiffLine],
    position: VirtualTextPosition,
) -> Option<DiffRendererPosition> {
    let line = lines.get(position.row)?;
    Some(DiffRendererPosition {
        row: position.row,
        character: line.text[..position.byte.min(line.text.len())]
            .chars()
            .count(),
    })
}

unsafe fn rich_edit_renderer_position(control: Handle, position: usize) -> DiffRendererPosition {
    const EM_GETLINE: u32 = 0x00c4;
    const EM_LINEFROMCHAR: u32 = 0x00c9;
    const EM_LINEINDEX: u32 = 0x00bb;
    const EM_LINELENGTH: u32 = 0x00c1;
    let row = unsafe { SendMessageW(control, EM_LINEFROMCHAR, position, 0) }.max(0) as usize;
    let line_start = unsafe { SendMessageW(control, EM_LINEINDEX, row, 0) }.max(0) as usize;
    let length = unsafe { SendMessageW(control, EM_LINELENGTH, line_start, 0) }.max(0) as usize;
    let mut buffer = vec![0u16; length.saturating_add(1).max(1)];
    buffer[0] = buffer.len() as u16;
    let copied = unsafe { SendMessageW(control, EM_GETLINE, row, buffer.as_mut_ptr() as isize) }
        .max(0) as usize;
    let line = String::from_utf16_lossy(&buffer[..copied.min(buffer.len())]);
    let byte = utf16_to_byte_offset(&line, position.saturating_sub(line_start));
    DiffRendererPosition {
        row,
        character: line[..byte].chars().count(),
    }
}

unsafe fn restore_diff_renderer_selection(app: &mut App, selection: DiffRendererSelection) {
    if app.virtual_diff_active {
        let Some(anchor) =
            virtual_diff_renderer_position(&app.virtual_diff_lines, selection.anchor)
        else {
            return;
        };
        let Some(caret) = virtual_diff_renderer_position(&app.virtual_diff_lines, selection.caret)
        else {
            return;
        };
        app.virtual_diff_text_selection
            .replace(VirtualTextSelection {
                anchor,
                caret,
                dragging: false,
            });
        unsafe {
            SendMessageW(app.virtual_diff, LB_SETSEL, 0, -1);
            SendMessageW(app.virtual_diff, LB_SETCURSEL, caret.row, 0);
            SendMessageW(app.virtual_diff, LB_SETSEL, 1, caret.row as isize);
            virtual_diff_scroll_row_into_view(app.virtual_diff, caret.row);
            InvalidateRect(app.virtual_diff, null(), 1);
        }
        return;
    }
    const EM_SCROLLCARET: u32 = 0x00b7;
    const EM_SETSEL: u32 = 0x00b1;
    let anchor = unsafe { rich_edit_renderer_offset(app.diff_view, selection.anchor) };
    let caret = unsafe { rich_edit_renderer_offset(app.diff_view, selection.caret) };
    if anchor < 0 || caret < 0 {
        return;
    }
    unsafe {
        SendMessageW(app.diff_view, EM_SETSEL, anchor as usize, caret as isize);
        SendMessageW(app.diff_view, EM_SCROLLCARET, 0, 0);
    }
}

fn virtual_diff_renderer_position(
    lines: &[VirtualDiffLine],
    position: DiffRendererPosition,
) -> Option<VirtualTextPosition> {
    let line = lines.get(position.row)?;
    Some(VirtualTextPosition {
        row: position.row,
        byte: line
            .text
            .char_indices()
            .nth(position.character)
            .map_or(line.text.len(), |(index, _)| index),
    })
}

unsafe fn rich_edit_renderer_offset(control: Handle, position: DiffRendererPosition) -> isize {
    const EM_GETLINE: u32 = 0x00c4;
    const EM_LINEINDEX: u32 = 0x00bb;
    const EM_LINELENGTH: u32 = 0x00c1;
    let line_start = unsafe { SendMessageW(control, EM_LINEINDEX, position.row, 0) };
    if line_start < 0 {
        return line_start;
    }
    let length =
        unsafe { SendMessageW(control, EM_LINELENGTH, line_start as usize, 0) }.max(0) as usize;
    let mut buffer = vec![0u16; length.saturating_add(1).max(1)];
    buffer[0] = buffer.len() as u16;
    let copied = unsafe {
        SendMessageW(
            control,
            EM_GETLINE,
            position.row,
            buffer.as_mut_ptr() as isize,
        )
    }
    .max(0) as usize;
    let utf16 = String::from_utf16_lossy(&buffer[..copied.min(buffer.len())])
        .chars()
        .take(position.character)
        .map(char::len_utf16)
        .sum::<usize>();
    line_start + utf16 as isize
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

fn spelling_choices(issues: &[SpellCheckIssue]) -> Vec<SpellingChoice> {
    let mut choices = Vec::new();
    for issue in issues {
        if issue.suggestions.is_empty() {
            choices.push(SpellingChoice {
                issue: issue.clone(),
                suggestion: None,
            });
        } else {
            choices.extend(issue.suggestions.iter().take(5).cloned().map(|suggestion| {
                SpellingChoice {
                    issue: issue.clone(),
                    suggestion: Some(suggestion),
                }
            }));
        }
    }
    choices
}

unsafe fn spelling_prompt(
    parent: Handle,
    issues: Vec<SpellCheckIssue>,
) -> io::Result<Option<(SpellCheckIssue, String)>> {
    if issues.is_empty() {
        let text = wide("No spelling issues found.");
        let caption = wide("Commit Message Spelling");
        unsafe { MessageBoxW(parent, text.as_ptr(), caption.as_ptr(), 0x0040) };
        return Ok(None);
    }
    let prompt = Box::new(RefCell::new(SpellingPrompt {
        list: null_mut(),
        choices: spelling_choices(&issues),
        done: false,
        replacement: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustSpellingPrompt");
    let title = wide("Commit Message Spelling");
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            320,
            160,
            660,
            430,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<SpellingPrompt>)
                .cast_mut()
                .cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        unsafe {
            create_control(
                window,
                "STATIC",
                "Select a suggested replacement and choose Apply.",
                WS_CHILD | WS_VISIBLE,
                16,
                14,
                610,
                28,
                instance,
                0,
            )
        };
        state.list = unsafe {
            create_control(
                window,
                "LISTBOX",
                "",
                WS_CHILD
                    | WS_VISIBLE
                    | WS_BORDER
                    | WS_VSCROLL
                    | WS_HSCROLL
                    | WS_TABSTOP
                    | LBS_NOTIFY
                    | LBS_NOINTEGRALHEIGHT,
                16,
                48,
                610,
                276,
                instance,
                SPELLING_LIST,
            )
        };
        for choice in &state.choices {
            let label = match &choice.suggestion {
                Some(suggestion) => format!(
                    "Line {}: {}  ->  {suggestion}",
                    choice.issue.line, choice.issue.word
                ),
                None => format!(
                    "Line {}: {}  (no suggestions)",
                    choice.issue.line, choice.issue.word
                ),
            };
            let label = wide(&label);
            unsafe { SendMessageW(state.list, LB_ADDSTRING, 0, label.as_ptr() as isize) };
        }
        if !state.choices.is_empty() {
            unsafe { SendMessageW(state.list, LB_SETCURSEL, 0, 0) };
        }
        unsafe {
            create_control(
                window,
                "BUTTON",
                "Apply",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | 0x0001,
                380,
                342,
                112,
                32,
                instance,
                SPELLING_APPLY,
            );
            create_control(
                window,
                "BUTTON",
                "Close",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                504,
                342,
                112,
                32,
                instance,
                SPELLING_CLOSE,
            );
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
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().replacement.take())
}

fn selected_repository_paths(
    prompt: &RepositoryChooserPrompt,
    selection_count: isize,
) -> Option<Vec<PathBuf>> {
    if prompt.single_select {
        let index = unsafe { SendMessageW(prompt.recent, LB_GETCURSEL, 0, 0) };
        let index = usize::try_from(index).ok()?;
        return prompt
            .paths
            .get(index)
            .cloned()
            .map(|path| vec![PathBuf::from(path)]);
    }
    let count = usize::try_from(selection_count).ok()?;
    if count == 0 {
        return None;
    }
    let mut indices = vec![0i32; count];
    let selected = unsafe {
        SendMessageW(
            prompt.recent,
            LB_GETSELITEMS,
            count,
            indices.as_mut_ptr() as isize,
        )
    };
    if selected != count as isize {
        return None;
    }
    Some(
        indices
            .into_iter()
            .filter_map(|index| usize::try_from(index).ok())
            .filter_map(|index| prompt.paths.get(index))
            .map(PathBuf::from)
            .collect(),
    )
}

unsafe fn choose_repositories(
    parent: Handle,
    paths: Vec<String>,
) -> io::Result<Option<Vec<PathBuf>>> {
    unsafe { choose_repository_paths(parent, paths, false) }
}

unsafe fn choose_recent_repository(
    parent: Handle,
    paths: Vec<String>,
) -> io::Result<Option<PathBuf>> {
    Ok(unsafe { choose_repository_paths(parent, paths, true) }?
        .and_then(|paths| paths.into_iter().next()))
}

unsafe fn choose_repository_paths(
    parent: Handle,
    paths: Vec<String>,
    single_select: bool,
) -> io::Result<Option<Vec<PathBuf>>> {
    let prompt = Box::new(RefCell::new(RepositoryChooserPrompt {
        recent: null_mut(),
        path: null_mut(),
        paths,
        single_select,
        done: false,
        selected: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustRepositoryChooserPrompt");
    let title = wide(if single_select {
        "Open Repository in New Tab"
    } else {
        "Choose Repositories"
    });
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            280,
            120,
            if single_select { 760 } else { 820 },
            if single_select { 440 } else { 600 },
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<RepositoryChooserPrompt>)
                .cast_mut()
                .cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    {
        let mut state = prompt.borrow_mut();
        unsafe {
            create_control(
                window,
                "STATIC",
                if single_select {
                    "Recent repositories (double-click or select and open)"
                } else {
                    "Recent repositories (Ctrl/Shift selects multiple)"
                },
                WS_CHILD | WS_VISIBLE,
                16,
                12,
                if single_select { 710 } else { 850 },
                24,
                instance,
                CHOOSER_RECENT_LABEL,
            )
        };
        let recent_style = WS_CHILD
            | WS_VISIBLE
            | WS_BORDER
            | WS_HSCROLL
            | WS_VSCROLL
            | WS_TABSTOP
            | LBS_NOTIFY
            | LBS_NOINTEGRALHEIGHT
            | if single_select { 0 } else { LBS_EXTENDEDSEL };
        state.recent = unsafe {
            create_control(
                window,
                "LISTBOX",
                "",
                recent_style,
                16,
                40,
                if single_select { 708 } else { 848 },
                if single_select { 210 } else { 390 },
                instance,
                CHOOSER_RECENT_LIST,
            )
        };
        for path in &state.paths {
            let label = wide(path);
            unsafe { SendMessageW(state.recent, LB_ADDSTRING, 0, label.as_ptr() as isize) };
        }
        unsafe { SendMessageW(state.recent, 0x0194, 1600, 0) };
        unsafe {
            create_control(
                window,
                "STATIC",
                if single_select {
                    "Repository path (paste or type)"
                } else {
                    "Or enter one additional repository path"
                },
                WS_CHILD | WS_VISIBLE,
                16,
                446,
                850,
                24,
                instance,
                CHOOSER_PATH_LABEL,
            )
        };
        state.path = unsafe {
            create_control(
                window,
                "EDIT",
                "",
                WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL,
                16,
                474,
                848,
                30,
                instance,
                CHOOSER_PATH,
            )
        };
        unsafe {
            create_control(
                window,
                "BUTTON",
                "Browse...",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                650,
                474,
                110,
                30,
                instance,
                CHOOSER_BROWSE,
            )
        };
        unsafe {
            create_control(
                window,
                "BUTTON",
                if single_select {
                    "Open"
                } else {
                    "Open Selected"
                },
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | 0x0001,
                if single_select { 414 } else { 518 },
                if single_select { 354 } else { 526 },
                150,
                52,
                instance,
                CHOOSER_OPEN,
            );
            create_control(
                window,
                "BUTTON",
                "Cancel",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                if single_select { 576 } else { 680 },
                if single_select { 354 } else { 526 },
                150,
                52,
                instance,
                CHOOSER_CANCEL,
            );
        }
    }
    unsafe { apply_modal_font(window) };
    let mut client = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe { GetClientRect(window, &mut client) };
    {
        let state = prompt.borrow();
        unsafe {
            layout_repository_chooser(
                window,
                &state,
                client.right - client.left,
                client.bottom - client.top,
            )
        };
    }
    unsafe { show_modal(parent, window) };
    unsafe { SetFocus(prompt.borrow().path) };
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
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().selected.take())
}

unsafe fn manage_pinned_repositories(parent: Handle, app: &mut App) {
    let pinned = match read_pinned_repository_paths() {
        Ok(paths) => paths,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    let mut paths = pinned_and_recent_repository_paths(&pinned, &[], &[], 0);
    for path in &app.recent_repositories {
        if !paths
            .iter()
            .any(|existing| same_recent_repository_path(existing, path))
        {
            paths.push(path.clone());
        }
    }
    let selected = match unsafe { pin_repositories_dialog(parent, paths, &pinned) } {
        Ok(Some(paths)) => paths,
        Ok(None) => return,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    match save_pinned_repositories_with(&pinned, &selected, &|| background_command("git")) {
        Ok(()) => set_text(app.status_text, "Pinned repositories saved."),
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            let text = wide(&error.to_string());
            unsafe {
                MessageBoxW(
                    parent,
                    text.as_ptr(),
                    wide("Pin repositories").as_ptr(),
                    0x0010,
                )
            };
        }
    }
}

unsafe fn pin_repositories_dialog(
    parent: Handle,
    paths: Vec<String>,
    pinned: &[String],
) -> io::Result<Option<Vec<String>>> {
    let controls = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES,
    };
    if unsafe { InitCommonControlsEx(&controls) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let prompt = Box::new(RefCell::new(PinRepositoriesPrompt {
        list: null_mut(),
        paths,
        done: false,
        selected: None,
    }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let window = unsafe {
        CreateWindowExW(
            0,
            wide("GitGuiRustPinRepositoriesPrompt").as_ptr(),
            wide("Pin / Unpin Repositories").as_ptr(),
            WS_OVERLAPPEDWINDOW,
            280,
            120,
            820,
            600,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<PinRepositoriesPrompt>)
                .cast_mut()
                .cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    let result = (|| -> io::Result<()> {
        let mut state = prompt.borrow_mut();
        unsafe {
            create_control(
                window,
                "STATIC",
                "Check repositories to pin; select a row and use Move Up / Move Down:",
                WS_CHILD | WS_VISIBLE,
                16,
                12,
                700,
                24,
                instance,
                CHOOSER_RECENT_LABEL,
            );
        }
        state.list = unsafe {
            create_control(
                window,
                "SysListView32",
                "",
                WS_CHILD
                    | WS_VISIBLE
                    | WS_BORDER
                    | WS_HSCROLL
                    | WS_VSCROLL
                    | WS_TABSTOP
                    | LVS_REPORT
                    | LVS_NOCOLUMNHEADER
                    | LVS_SINGLESEL,
                16,
                40,
                760,
                450,
                instance,
                PIN_LIST,
            )
        };
        if state.list.is_null() {
            return Err(io::Error::last_os_error());
        }
        unsafe {
            SendMessageW(
                state.list,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                LVS_EX_CHECKBOXES as usize,
                LVS_EX_CHECKBOXES as isize,
            );
        }
        let column = LVCOLUMNW {
            mask: LVCF_WIDTH,
            cx: 1600,
            ..Default::default()
        };
        if unsafe {
            SendMessageW(
                state.list,
                LVM_INSERTCOLUMNW,
                0,
                (&column as *const LVCOLUMNW) as isize,
            )
        } == -1
        {
            return Err(io::Error::other(
                "Could not create the pinned repository list.",
            ));
        }
        for (index, path) in state.paths.iter().enumerate() {
            let mut label = wide(path);
            let item = LVITEMW {
                mask: LVIF_TEXT | LVIF_STATE,
                iItem: index as i32,
                pszText: label.as_mut_ptr(),
                stateMask: LVIS_STATEIMAGEMASK,
                state: if pinned
                    .iter()
                    .any(|pin| same_recent_repository_path(pin, path))
                {
                    2 << 12
                } else {
                    1 << 12
                },
                ..Default::default()
            };
            if unsafe {
                SendMessageW(
                    state.list,
                    LVM_INSERTITEMW,
                    0,
                    (&item as *const LVITEMW) as isize,
                )
            } == -1
            {
                return Err(io::Error::other(
                    "Could not populate the pinned repository list.",
                ));
            }
        }
        for (id, label, style) in [
            (PIN_MOVE_UP, "Move Up", 0),
            (PIN_MOVE_DOWN, "Move Down", 0),
            (PIN_SAVE, "Save", 0x0001),
            (PIN_CANCEL, "Cancel", 0),
        ] {
            let control = unsafe {
                create_control(
                    window,
                    "BUTTON",
                    label,
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
                    0,
                    0,
                    150,
                    40,
                    instance,
                    id,
                )
            };
            if control.is_null() {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        unsafe { DestroyWindow(window) };
        return Err(error);
    }
    unsafe { apply_modal_font(window) };
    let mut client = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe { GetClientRect(window, &mut client) };
    unsafe { layout_pin_repositories(window, &prompt.borrow(), client.right, client.bottom) };
    unsafe { show_modal(parent, window) };
    unsafe { SetFocus(prompt.borrow().list) };
    let mut message = std::mem::MaybeUninit::<Message>::uninit();
    loop {
        if prompt.borrow().done {
            break;
        }
        let result = unsafe { GetMessageW(message.as_mut_ptr(), null_mut(), 0, 0) };
        if result <= 0 {
            unsafe {
                DestroyWindow(window);
                EnableWindow(parent, 1);
            }
            if result == -1 {
                return Err(io::Error::last_os_error());
            }
            break;
        }
        let message = unsafe { message.assume_init_ref() };
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
        } else if unsafe { IsDialogMessageW(window, message) } == 0 {
            unsafe {
                TranslateMessage(message);
                DispatchMessageW(message);
            }
        }
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(prompt.borrow_mut().selected.take())
}

unsafe fn layout_pin_repositories(
    window: Handle,
    state: &PinRepositoriesPrompt,
    width: i32,
    height: i32,
) {
    if state.list.is_null() {
        return;
    }
    let line = unsafe { window_ui_line_height(window) };
    let margin = (line / 2).max(16);
    let gap = (line / 3).max(8);
    let button_height = line + 2 * gap;
    let button_width = (line * 5).max(150);
    let bottom = (height - gap - button_height).max(1);
    let move_top = (bottom - gap - button_height).max(1);
    let list_top = gap + line + 2 * gap;
    unsafe {
        MoveWindow(
            GetDlgItem(window, i32::from(CHOOSER_RECENT_LABEL)),
            margin,
            gap,
            (width - 2 * margin).max(1),
            line + gap,
            1,
        );
        MoveWindow(
            state.list,
            margin,
            list_top,
            (width - 2 * margin).max(1),
            (move_top - gap - list_top).max(1),
            1,
        );
        SendMessageW(
            state.list,
            LVM_SETCOLUMNWIDTH,
            0,
            (width - 2 * margin).max(1600) as isize,
        );
        MoveWindow(
            GetDlgItem(window, i32::from(PIN_MOVE_UP)),
            margin,
            move_top,
            button_width,
            button_height,
            1,
        );
        MoveWindow(
            GetDlgItem(window, i32::from(PIN_MOVE_DOWN)),
            margin + button_width + gap,
            move_top,
            button_width,
            button_height,
            1,
        );
        MoveWindow(
            GetDlgItem(window, i32::from(PIN_CANCEL)),
            (width - margin - button_width).max(margin),
            bottom,
            button_width,
            button_height,
            1,
        );
        MoveWindow(
            GetDlgItem(window, i32::from(PIN_SAVE)),
            (width - margin - 2 * button_width - gap).max(margin),
            bottom,
            button_width,
            button_height,
            1,
        );
    }
}

unsafe fn move_pin_repository(state: &mut PinRepositoriesPrompt, up: bool) -> io::Result<()> {
    let index = unsafe {
        SendMessageW(
            state.list,
            LVM_GETNEXTITEM,
            usize::MAX,
            LVNI_SELECTED as isize,
        )
    };
    let Ok(index) = usize::try_from(index) else {
        return Ok(());
    };
    let target = if up {
        index.checked_sub(1)
    } else {
        index
            .checked_add(1)
            .filter(|target| *target < state.paths.len())
    };
    let Some(target) = target else {
        return Ok(());
    };
    let checked = unsafe {
        SendMessageW(
            state.list,
            LVM_GETITEMSTATE,
            index,
            LVIS_STATEIMAGEMASK as isize,
        )
    } as u32;
    let mut label = wide(&state.paths[index]);
    let item = LVITEMW {
        mask: LVIF_TEXT | LVIF_STATE,
        iItem: target as i32,
        pszText: label.as_mut_ptr(),
        stateMask: LVIS_STATEIMAGEMASK | LVIS_SELECTED | LVIS_FOCUSED,
        state: checked | LVIS_SELECTED | LVIS_FOCUSED,
        ..Default::default()
    };
    if unsafe { SendMessageW(state.list, LVM_DELETEITEM, index, 0) } == 0 {
        return Err(io::Error::other("Could not move the selected repository."));
    }
    if unsafe {
        SendMessageW(
            state.list,
            LVM_INSERTITEMW,
            0,
            (&item as *const LVITEMW) as isize,
        )
    } == -1
    {
        return Err(io::Error::other(
            "Could not move the selected repository; reopen the dialog.",
        ));
    }
    state.paths.swap(index, target);
    unsafe {
        SendMessageW(state.list, LVM_ENSUREVISIBLE, target, 0);
        SetFocus(state.list);
    }
    Ok(())
}

unsafe extern "system" fn pin_repositories_prompt_proc(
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
        unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<PinRepositoriesPrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_SIZE => {
            if let Ok(state) = unsafe { &*prompt }.try_borrow() {
                unsafe {
                    layout_pin_repositories(
                        window,
                        &state,
                        lparam as u16 as i32,
                        ((lparam as u64 >> 16) as u16) as i32,
                    )
                };
            }
        }
        WM_COMMAND if matches!((wparam & 0xffff) as u16, PIN_MOVE_UP | PIN_MOVE_DOWN) => {
            let Ok(mut state) = unsafe { &*prompt }.try_borrow_mut() else {
                return 0;
            };
            if let Err(error) =
                unsafe { move_pin_repository(&mut state, (wparam & 0xffff) as u16 == PIN_MOVE_UP) }
            {
                unsafe {
                    MessageBoxW(
                        window,
                        wide(&error.to_string()).as_ptr(),
                        wide("Pin repositories").as_ptr(),
                        0x0010,
                    )
                };
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        WM_COMMAND if (wparam & 0xffff) as u16 == PIN_SAVE => {
            let Ok(mut state) = unsafe { &*prompt }.try_borrow_mut() else {
                return 0;
            };
            let selected: Vec<String> = state
                .paths
                .iter()
                .enumerate()
                .filter(|(index, _)| {
                    (unsafe {
                        SendMessageW(
                            state.list,
                            LVM_GETITEMSTATE,
                            *index,
                            LVIS_STATEIMAGEMASK as isize,
                        )
                    }) == (2 << 12)
                })
                .map(|(_, path)| path.clone())
                .collect();
            if selected.len() > PINNED_REPOSITORY_LIMIT {
                unsafe {
                    MessageBoxW(
                        window,
                        wide("At most 100 repositories can be pinned.").as_ptr(),
                        wide("Pin repositories").as_ptr(),
                        0x0010,
                    )
                };
                return 0;
            }
            state.selected = Some(selected);
            state.done = true;
            unsafe { DestroyWindow(window) };
        }
        WM_CLOSE | WM_COMMAND if message == WM_CLOSE || (wparam & 0xffff) as u16 == PIN_CANCEL => {
            if let Ok(mut state) = unsafe { &*prompt }.try_borrow_mut() {
                state.done = true;
                unsafe { DestroyWindow(window) };
            }
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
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

unsafe fn register_repository_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustRepositoryPrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(repository_prompt_proc),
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

unsafe fn register_spelling_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustSpellingPrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(spelling_prompt_proc),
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

unsafe fn register_repository_chooser_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustRepositoryChooserPrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(repository_chooser_prompt_proc),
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

unsafe fn register_pin_repositories_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustPinRepositoriesPrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(pin_repositories_prompt_proc),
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

unsafe fn register_worktree_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustWorktreePrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(worktree_prompt_proc),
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

unsafe fn register_diagnostic_prompt_class(instance: Handle) -> io::Result<()> {
    let class_name = wide("GitGuiRustDiagnosticPrompt");
    let window_class = WindowClassW {
        style: 0x0001 | 0x0002,
        window_proc: Some(diagnostic_prompt_proc),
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

unsafe fn diagnostic_prompt(parent: Handle, text: &str) -> io::Result<()> {
    unsafe { text_prompt(parent, "Git Diagnostic Details", text, 840, 520) }
}

unsafe fn about_prompt(parent: Handle, text: &str) -> io::Result<()> {
    unsafe { text_prompt(parent, "About Git GUI Rust", text, 760, 300) }
}

unsafe fn text_prompt(
    parent: Handle,
    title: &str,
    text: &str,
    width: i32,
    height: i32,
) -> io::Result<()> {
    let prompt = Box::new(RefCell::new(DiagnosticPrompt { done: false }));
    let instance = unsafe { GetModuleHandleW(null()) };
    let class_name = wide("GitGuiRustDiagnosticPrompt");
    let title = wide(title);
    let window = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            320,
            160,
            width,
            height,
            parent,
            null_mut(),
            instance,
            (&*prompt as *const RefCell<DiagnosticPrompt>)
                .cast_mut()
                .cast(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    let text_control = unsafe {
        create_control(
            window,
            "RICHEDIT50W",
            "",
            WS_CHILD
                | WS_VISIBLE
                | WS_VSCROLL
                | WS_HSCROLL
                | WS_BORDER
                | ES_MULTILINE
                | ES_AUTOVSCROLL
                | ES_AUTOHSCROLL
                | ES_READONLY,
            12,
            12,
            width - 40,
            height - 90,
            instance,
            DIAGNOSTIC_TEXT,
        )
    };
    set_multiline_text(text_control, text);
    let font = GuiFont::diff_default();
    let font_handles = unsafe { GuiFontHandles::new(window, &font, &font) };
    font_handles.apply_to_window(window, &[text_control]);
    unsafe {
        create_control(
            window,
            "BUTTON",
            "Close",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | 0x0001,
            width - 128,
            height - 50,
            100,
            30,
            instance,
            DIAGNOSTIC_CLOSE,
        );
        show_modal(parent, window);
        UpdateWindow(window);
    }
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
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
        if unsafe { IsDialogMessageW(window, message) } != 0 {
            continue;
        }
        unsafe { TranslateMessage(message) };
        unsafe { DispatchMessageW(message) };
    }
    unsafe { EnableWindow(parent, 1) };
    Ok(())
}

unsafe extern "system" fn diagnostic_prompt_proc(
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
        unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<DiagnosticPrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND if wparam as u16 == DIAGNOSTIC_CLOSE => {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            return 0;
        }
        WM_SIZE => {
            let width = (lparam as u16 as i32).max(400);
            let height = ((lparam as u64 >> 16) as u16 as i32).max(220);
            let close = unsafe { GetDlgItem(window, i32::from(DIAGNOSTIC_CLOSE)) };
            let text = unsafe { GetDlgItem(window, i32::from(DIAGNOSTIC_TEXT)) };
            unsafe {
                MoveWindow(text, 12, 12, width - 24, height - 64, 1);
                MoveWindow(close, width - 112, height - 44, 100, 30, 1);
            }
            return 0;
        }
        WM_CLOSE => {
            unsafe { &*prompt }.borrow_mut().done = true;
            unsafe { DestroyWindow(window) };
            0
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

unsafe extern "system" fn worktree_prompt_proc(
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
        unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<WorktreePrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if notification != BN_CLICKED || !matches!(id, WORKTREE_OPEN | WORKTREE_CLOSE) {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            if id == WORKTREE_OPEN {
                let selected = unsafe { SendMessageW(state.list, LB_GETCURSEL, 0, 0) };
                let Some(worktree) = usize::try_from(selected)
                    .ok()
                    .and_then(|index| state.worktrees.get(index))
                else {
                    let text = wide("Select a worktree.");
                    unsafe { MessageBoxW(window, text.as_ptr(), null(), 0x0010) };
                    return 0;
                };
                if worktree.path == state.current {
                    let text = wide("This worktree is already active.");
                    unsafe { MessageBoxW(window, text.as_ptr(), null(), 0x0040) };
                    return 0;
                }
                if worktree.bare {
                    let text = wide("Bare repository worktrees cannot be opened as GUI tabs.");
                    unsafe { MessageBoxW(window, text.as_ptr(), null(), 0x0010) };
                    return 0;
                }
                if worktree.prunable || !worktree.path.is_dir() {
                    let text = wide(if worktree.prunable {
                        "This linked worktree is prunable or missing and cannot be opened. Run Git worktree prune/remove first."
                    } else {
                        "This worktree path no longer exists."
                    });
                    unsafe { MessageBoxW(window, text.as_ptr(), null(), 0x0010) };
                    return 0;
                }
                state.selected = Some(worktree.path.clone());
            }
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

unsafe extern "system" fn repository_chooser_prompt_proc(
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
    let prompt = unsafe {
        GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<RepositoryChooserPrompt>
    };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_SIZE => {
            let Ok(state) = (unsafe { &*prompt }).try_borrow() else {
                return 0;
            };
            let width = lparam as u16 as i32;
            let height = ((lparam as u64 >> 16) as u16) as i32;
            unsafe { layout_repository_chooser(window, &state, width, height) };
            return 0;
        }
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if !matches!(
                id,
                CHOOSER_RECENT_LIST | CHOOSER_BROWSE | CHOOSER_OPEN | CHOOSER_CANCEL
            ) {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            let double_clicked_recent =
                state.single_select && id == CHOOSER_RECENT_LIST && notification == 2;
            if !double_clicked_recent && notification != BN_CLICKED {
                return 0;
            }
            if id == CHOOSER_CANCEL {
                state.done = true;
                unsafe { DestroyWindow(window) };
                return 0;
            }
            if id == CHOOSER_BROWSE {
                match unsafe { choose_repository_folder_titled(window, "Choose Repository Folder") }
                {
                    Ok(Some(path)) => set_text(state.path, &path.to_string_lossy()),
                    Ok(None) => {}
                    Err(error) => {
                        let text = wide(&error.to_string());
                        unsafe { MessageBoxW(window, text.as_ptr(), null(), 0x0010) };
                    }
                }
                return 0;
            }
            let selection_count = unsafe { SendMessageW(state.recent, LB_GETSELCOUNT, 0, 0) };
            let typed = if state.path.is_null() {
                String::new()
            } else {
                get_text(state.path)
            };
            let mut paths = selected_repository_paths(&state, selection_count).unwrap_or_default();
            if !typed.trim().is_empty() {
                paths.push(PathBuf::from(typed.trim()));
            }
            if paths.is_empty() {
                let text = wide(if state.single_select {
                    "Select a recent repository."
                } else {
                    "Select recent repositories or enter a repository path."
                });
                unsafe { MessageBoxW(window, text.as_ptr(), null(), 0x0010) };
                return 0;
            }
            state.selected = Some(paths);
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

unsafe fn layout_repository_chooser(
    window: Handle,
    state: &RepositoryChooserPrompt,
    width: i32,
    height: i32,
) {
    let width = width.max(1);
    let height = height.max(1);
    let line_height = unsafe { window_ui_line_height(window) };
    let horizontal_margin = (line_height / 2).max(16);
    let gap = (line_height / 3).max(8);
    let bottom_margin = gap;
    let label_height = line_height + gap;
    let edit_height = line_height + gap;
    let button_height = line_height + gap * 2;
    let button_width = (line_height * 5).max(150);
    let button_gap = gap;
    let button_top = (height - bottom_margin - button_height).max(1);
    unsafe {
        MoveWindow(
            GetDlgItem(window, i32::from(CHOOSER_RECENT_LABEL)),
            horizontal_margin,
            gap,
            (width - horizontal_margin * 2).max(1),
            label_height,
            1,
        );
    }
    let list_top = gap + label_height + gap;
    let path_edit_top = button_top - gap - edit_height;
    let path_label_top = path_edit_top - gap - label_height;
    let browse_width = (line_height * 4).max(110);
    unsafe {
        MoveWindow(
            state.recent,
            horizontal_margin,
            list_top,
            (width - horizontal_margin * 2).max(1),
            (path_label_top - gap - list_top).max(1),
            1,
        );
        MoveWindow(
            GetDlgItem(window, i32::from(CHOOSER_PATH_LABEL)),
            horizontal_margin,
            path_label_top,
            (width - horizontal_margin * 2).max(1),
            label_height,
            1,
        );
        MoveWindow(
            state.path,
            horizontal_margin,
            path_edit_top,
            (width - horizontal_margin * 2 - gap - browse_width).max(1),
            edit_height,
            1,
        );
        MoveWindow(
            GetDlgItem(window, i32::from(CHOOSER_BROWSE)),
            width - horizontal_margin - browse_width,
            path_edit_top,
            browse_width,
            edit_height,
            1,
        );
    }
    let cancel_left = (width - horizontal_margin - button_width).max(horizontal_margin);
    let open_left = (cancel_left - button_gap - button_width).max(horizontal_margin);
    unsafe {
        MoveWindow(
            GetDlgItem(window, i32::from(CHOOSER_OPEN)),
            open_left,
            button_top,
            button_width,
            button_height,
            1,
        );
        MoveWindow(
            GetDlgItem(window, i32::from(CHOOSER_CANCEL)),
            cancel_left,
            button_top,
            button_width,
            button_height,
            1,
        );
    }
}

unsafe extern "system" fn spelling_prompt_proc(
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
        unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<SpellingPrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if notification != BN_CLICKED || !matches!(id, SPELLING_APPLY | SPELLING_CLOSE) {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            if id == SPELLING_APPLY {
                let selected = unsafe { SendMessageW(state.list, LB_GETCURSEL, 0, 0) };
                let Some(choice) = usize::try_from(selected)
                    .ok()
                    .and_then(|index| state.choices.get(index))
                    .filter(|choice| choice.suggestion.is_some())
                else {
                    let text = wide("Select a suggested replacement.");
                    unsafe { MessageBoxW(window, text.as_ptr(), null(), 0x0010) };
                    return 0;
                };
                state.replacement = choice
                    .suggestion
                    .clone()
                    .map(|suggestion| (choice.issue.clone(), suggestion));
            }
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

unsafe extern "system" fn repository_prompt_proc(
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
        unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) as *mut RefCell<RepositoryPrompt> };
    if prompt.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    match message {
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if notification != BN_CLICKED
                || !matches!(
                    id,
                    REPOSITORY_OK
                        | REPOSITORY_CANCEL
                        | REPOSITORY_BROWSE_SOURCE
                        | REPOSITORY_BROWSE_DESTINATION
                )
            {
                return 0;
            }
            let Ok(mut state) = (unsafe { &*prompt }).try_borrow_mut() else {
                return 0;
            };
            if id == REPOSITORY_CANCEL {
                state.done = true;
                unsafe { DestroyWindow(window) };
                return 0;
            }
            if matches!(id, REPOSITORY_BROWSE_SOURCE | REPOSITORY_BROWSE_DESTINATION) {
                let title = if id == REPOSITORY_BROWSE_SOURCE {
                    "Choose Clone Source"
                } else {
                    "Choose Destination Folder"
                };
                match unsafe { choose_repository_folder_titled(window, title) } {
                    Ok(Some(path)) => {
                        set_text(
                            if id == REPOSITORY_BROWSE_SOURCE {
                                state.source
                            } else {
                                state.destination
                            },
                            &path.to_string_lossy(),
                        );
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let text = wide(&error.to_string());
                        unsafe { MessageBoxW(window, text.as_ptr(), null(), 0x0010) };
                    }
                }
                return 0;
            }
            let path = PathBuf::from(get_text(state.destination).trim());
            if path.as_os_str().is_empty() || !path.is_absolute() {
                let text = wide("Enter an absolute destination directory.");
                unsafe { MessageBoxW(window, text.as_ptr(), null(), 0x0010) };
                return 0;
            }
            let operation = if state.cloning {
                let source = get_text(state.source).trim().to_owned();
                if source.is_empty() {
                    let text = wide("Enter a repository URL or local source path.");
                    unsafe { MessageBoxW(window, text.as_ptr(), null(), 0x0010) };
                    return 0;
                }
                let selected = unsafe { SendMessageW(state.clone_mode, CB_GETCURSEL, 0, 0) };
                let mode = match selected {
                    1 => CloneMode::FullCopy,
                    2 => CloneMode::Shared,
                    _ => CloneMode::Standard,
                };
                let recursive =
                    unsafe { SendMessageW(state.recursive, BM_GETCHECK, 0, 0) } == BST_CHECKED;
                RepositoryPromptOperation::Clone {
                    source,
                    path,
                    mode,
                    recursive,
                }
            } else {
                RepositoryPromptOperation::Create(path)
            };
            state.operation = Some(operation);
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
                        let max_recent_repositories = if global {
                            match get_text(state.max_recent)
                                .trim()
                                .parse::<usize>()
                                .ok()
                                .filter(|value| *value <= 100)
                            {
                                Some(value) => Some(value),
                                None => {
                                    let text =
                                        wide("Maximum recent repositories must be 0 through 100.");
                                    unsafe { MessageBoxW(window, text.as_ptr(), null(), 0x0010) };
                                    return 0;
                                }
                            }
                        } else {
                            None
                        };
                        state.values = Some(OptionsResult {
                            options,
                            global,
                            fonts,
                            max_recent_repositories,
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
                    unsafe { EnableWindow(state.max_recent, i32::from(global)) };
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

fn main_control_command_is_routed(id: u16, notification: u16) -> bool {
    match id {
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
        | ID_CHECK_SPELLING
        | ID_OPEN_SUBMODULE
        | ID_TOGGLE_SUBMODULE
        | ID_WORKTREES
        | ID_STORY_ASSIGNMENT
        | ID_STORY_DETAILS
        | ID_STORY_REFRESH
        | ID_GROUP_BY_STORY
        | ID_GROUP_BY_REPOSITORY
        | ID_EXPAND_ALL_STORIES
        | ID_COLLAPSE_ALL_STORIES
        | ID_REPOSITORY_TAB_LEFT
        | ID_REPOSITORY_TAB_RIGHT
        | ID_NEXT_REPOSITORY
        | ID_PREVIOUS_REPOSITORY
        | ID_TAB_CONTROLS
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
        | ID_OPEN_REPOSITORY
        | ID_CHOOSE_REPOSITORIES
        | ID_OPEN_RECENT_REPOSITORY
        | ID_CREATE_REPOSITORY
        | ID_CLONE_REPOSITORY
        | ID_CLOSE_REPOSITORY
        | ID_EDIT_UNDO
        | ID_EDIT_REDO
        | ID_RESCAN_ALL
        | ID_DIFF_CONTEXT_LESS
        | ID_DIFF_CONTEXT_MORE
        | ID_DIFF_WHOLE_FILE
        | ID_DIFF_SIDE_BY_SIDE
        | ID_DIFF_RENDERER
        | ID_ONLINE_DOCUMENTATION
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
        | ID_DIFF_SEARCH_COMMAND
        | ID_PUSH_DIALOG => notification == BN_CLICKED,
        ID_BROWSE_FILES => notification == BN_CLICKED,
        ID_STAGED_LIST | ID_UNSTAGED_LIST | ID_HISTORY_LIST | ID_VIRTUAL_DIFF => {
            notification == LBN_SELCHANGE
                || (notification == LBN_DBLCLK && !matches!(id, ID_HISTORY_LIST | ID_VIRTUAL_DIFF))
        }
        ID_BRANCH_LIST | ID_REMOTE_LIST | ID_TAG_LIST | ID_TOOL_LIST => {
            notification == CBN_SELCHANGE
        }
        ID_BRANCH_NAME | ID_TAG_NAME | ID_COMMIT_MESSAGE => notification == EN_CHANGE,
        _ => false,
    }
}

fn main_menu_command_has_direct_handler(id: u16) -> bool {
    matches!(
        id,
        ID_QUIT
            | ID_ABOUT
            | ID_SHOW_LAST_ERROR
            | ID_EDIT_UNDO
            | ID_EDIT_REDO
            | ID_EDIT_CUT
            | ID_EDIT_COPY
            | ID_EDIT_PASTE
            | ID_EDIT_DELETE
            | ID_EDIT_SELECT_ALL
            | ID_RESCAN_ALL
            | ID_DIFF_CONTEXT_LESS
            | ID_DIFF_CONTEXT_MORE
            | ID_DIFF_WHOLE_FILE
            | ID_DIFF_SIDE_BY_SIDE
            | ID_DIFF_RENDERER
            | ID_ONLINE_DOCUMENTATION
            | ID_AMEND_CHECK
            | ID_CHECK_SPELLING
            | ID_OPEN_SUBMODULE
            | ID_TOGGLE_SUBMODULE
            | ID_WORKTREES
            | ID_STORY_ASSIGNMENT
            | ID_GROUP_BY_STORY
            | ID_GROUP_BY_REPOSITORY
            | ID_EXPAND_ALL_STORIES
            | ID_COLLAPSE_ALL_STORIES
            | ID_TOGGLE_STORY_GROUP
            | ID_TOGGLE_REPOSITORY_GROUP
            | ID_STORY_DETAILS
            | ID_STORY_REFRESH
            | ID_REPOSITORY_TAB_LEFT
            | ID_REPOSITORY_TAB_RIGHT
            | ID_NEXT_REPOSITORY
            | ID_PREVIOUS_REPOSITORY
            | ID_CHECKOUT_REVISION
            | ID_RENAME_BRANCH
            | ID_RESET_BRANCH
            | ID_DATABASE_STATS
            | ID_DATABASE_COMPRESS
            | ID_DATABASE_VERIFY
    )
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
        let handled = lparam == 0 || main_control_command_is_routed(id, notification);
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
            // Like DefDlgProc: DefWindowProc would focus the frame itself on
            // reactivation, so Alt+Tab back would lose the focused list or diff.
            let restore = if focused {
                let saved = std::mem::replace(&mut state.saved_focus, null_mut());
                (!saved.is_null()
                    && unsafe { IsChild(window, saved) } != 0
                    && unsafe { IsWindowVisible(saved) } != 0)
                    .then_some(saved)
            } else {
                let current = unsafe { GetFocus() };
                if unsafe { IsChild(window, current) } != 0 {
                    state.saved_focus = current;
                }
                None
            };
            if observe_window_focus(&mut state, focused) {
                unsafe { refresh(&mut state) };
            }
            if let Some(control) = restore {
                drop(state);
                unsafe { SetFocus(control) };
                return 0;
            }
        }
        WM_SIZE => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            unsafe { resize_controls(&mut state, lparam) };
        }
        WM_ERASEBKGND => {
            let result = unsafe { DefWindowProcW(window, message, wparam, lparam) };
            if let Ok(state) = (unsafe { &*app }).try_borrow() {
                unsafe { draw_main_tcl_frames(window, &state, wparam as Handle) };
            } else {
                unsafe { request_deferred_repaint(window) };
            }
            return result;
        }
        WM_APP_REPAINT => {
            const RDW_INVALIDATE: u32 = 0x0001;
            const RDW_ERASE: u32 = 0x0004;
            const RDW_ALLCHILDREN: u32 = 0x0080;
            REPAINT_PENDING.set(false);
            unsafe {
                RedrawWindow(
                    window,
                    null(),
                    null_mut(),
                    RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
                )
            };
            return 0;
        }
        WM_APP_MOVE_TAB => {
            let source = wparam;
            let target_display = lparam.max(0) as usize;
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            let active_root = state.repository.root().to_path_buf();
            let displayed = repository_display_indices(&state);
            let Some(target) = displayed.get(target_display).copied() else {
                return 0;
            };
            if source == target {
                if state.worker.is_some()
                    || state.repository_receiver.is_some()
                    || state.refresh_receiver.is_some()
                    || state.diff_receiver.is_some()
                {
                    unsafe {
                        SendMessageW(
                            state.repository_tabs,
                            0x130c,
                            repository_display_indices(&state)
                                .iter()
                                .position(|index| *index == state.active_repo)
                                .unwrap_or(0),
                            0,
                        )
                    };
                    set_text(state.status_text, "Wait for the current Git operation.");
                    return 0;
                }
                if unsafe { switch_repository(&mut state, source) } {
                    let title = wide(&main_window_title(state.repository.root()));
                    unsafe { SetWindowTextW(window, title.as_ptr()) };
                }
                return 0;
            }
            if let Some(_index) = reorder_repository(&mut state.repos, source, target) {
                state.active_repo = state
                    .repos
                    .iter()
                    .position(|repo| repo.repository.root() == active_root)
                    .unwrap_or(state.active_repo.min(state.repos.len().saturating_sub(1)));
                state.repository_order = state
                    .repos
                    .iter()
                    .map(|repo| repo.repository.root().to_path_buf())
                    .collect();
                unsafe { rebuild_repository_tabs(&state) };
                persist_win32_session(&state);
                set_text(
                    state.status_text,
                    &format!("Moved repository tab to position {}.", target_display + 1),
                );
            }
            return 0;
        }
        WM_APP_TAB_CENTRE => {
            let tabs = unsafe { GetDlgItem(window, i32::from(ID_REPOSITORY_TABS)) };
            let mut rect = Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if unsafe { SendMessageW(tabs, 0x130a, wparam, &mut rect as *mut Rect as isize) } == 0 {
                return -1;
            }
            let x = (rect.left + rect.right) / 2;
            let y = (rect.top + rect.bottom) / 2;
            return ((y as isize) << 32) | x as isize;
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
                if state.virtual_diff_active {
                    let row_height = state.fonts.as_ref().map_or(20, |fonts| {
                        virtual_diff_row_height(fonts.diff_line) as usize
                    });
                    unsafe {
                        SendMessageW(state.virtual_diff, LB_SETITEMHEIGHT, 0, row_height as isize);
                    }
                }
            }
        }
        0x001a => unsafe {
            InvalidateRect(window, null(), 1);
        },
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
            if let Some(drag) = state.pane_drag.take() {
                if matches!(drag, PaneDrag::FileColumn) {
                    state.file_column_pinned = true;
                } else {
                    state.file_list_split_pinned = true;
                }
                unsafe { ReleaseCapture() };
            }
        }
        0x0203 => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            let (x, y) = mouse_position(lparam);
            if let Some(drag) = state
                .pane_geometry
                .zip(state.pane_bounds)
                .and_then(|(panes, bounds)| pane_drag_at(x, y, panes, bounds))
            {
                match drag {
                    PaneDrag::FileColumn => state.file_column_pinned = false,
                    PaneDrag::StagedHeight => state.file_list_split_pinned = false,
                }
                unsafe { relayout(&mut state) };
                return 0;
            }
        }
        WM_CONTEXTMENU => {
            let control = wparam as Handle;
            if control == unsafe { GetDlgItem(window, i32::from(ID_REPOSITORY_TABS)) } {
                const TCM_GETITEMRECT: u32 = 0x130a;
                const TCM_GETCURSEL: u32 = 0x130b;
                let mut point = Point {
                    x: lparam as u16 as i16 as i32,
                    y: ((lparam as u64 >> 16) as u16 as i16) as i32,
                };
                // Shift+F10 / the Menu key report (-1, -1): target the selected tab.
                let keyboard = point.x == -1 && point.y == -1;
                let mut screen = point;
                let hit = if keyboard {
                    let selected = unsafe { SendMessageW(control, TCM_GETCURSEL, 0, 0) };
                    let mut rect = Rect {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    if selected >= 0
                        && unsafe {
                            SendMessageW(
                                control,
                                TCM_GETITEMRECT,
                                selected as usize,
                                &mut rect as *mut Rect as isize,
                            )
                        } != 0
                    {
                        screen = Point {
                            x: rect.left,
                            y: rect.bottom,
                        };
                        unsafe { ClientToScreen(control, &mut screen) };
                        Some(selected as usize)
                    } else {
                        None
                    }
                } else {
                    unsafe { ScreenToClient(control, &mut point) };
                    unsafe { repository_tab_index_at(control, point.x, point.y) }
                };
                if let Some(display_index) = hit {
                    let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                        return 0;
                    };
                    let Some(repository_index) = repository_display_indices(&state)
                        .get(display_index)
                        .copied()
                    else {
                        return 0;
                    };
                    if state.active_repo != repository_index
                        && !state.worker.is_some()
                        && !state.repository_receiver.is_some()
                        && !state.refresh_receiver.is_some()
                        && !state.diff_receiver.is_some()
                    {
                        unsafe { switch_repository(&mut state, repository_index) };
                        unsafe { SendMessageW(control, 0x130c, display_index, 0) };
                    }
                    unsafe { show_repository_tab_menu(window, &mut state, screen.x, screen.y) };
                }
                return 0;
            }
            let kind = if control == unsafe { GetDlgItem(window, i32::from(ID_DIFF)) }
                || control == unsafe { GetDlgItem(window, i32::from(ID_VIRTUAL_DIFF)) }
            {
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
                if matches!(kind, ContextMenuKind::File) || control == state.virtual_diff {
                    let mut client = point;
                    unsafe { ScreenToClient(control, &mut client) };
                    let packed = (client.x as u16 as usize) | ((client.y as u16 as usize) << 16);
                    let result =
                        unsafe { SendMessageW(control, LB_ITEMFROMPOINT, packed, 0) } as isize;
                    let row = result as u32 & 0xffff;
                    if result >= 0 && (result as u32 & 0x1_0000) == 0 {
                        unsafe {
                            if control == state.virtual_diff
                                && SendMessageW(control, LB_GETSEL, row as usize, 0) != 0
                            {
                                SendMessageW(control, LB_SETCURSEL, row as usize, 0);
                            } else {
                                SendMessageW(control, LB_SETSEL, 0, -1);
                                SendMessageW(control, LB_SETCURSEL, row as usize, 0);
                                SendMessageW(control, LB_SETSEL, 1, row as isize);
                            }
                        }
                        if control != state.virtual_diff {
                            let staged = control == state.staged_list;
                            unsafe { select_file(&mut state, staged) };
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
            if let Some(index) = recent_repository_command_index(id) {
                if let Some(path) = state.recent_repositories.get(index).cloned() {
                    unsafe { start_repository_paths(&mut state, vec![PathBuf::from(path)]) };
                } else {
                    set_text(
                        state.status_text,
                        "Recent repository is no longer available.",
                    );
                }
                return 0;
            }
            if id == ID_PIN_REPOSITORIES {
                unsafe { manage_pinned_repositories(window, &mut state) };
                return 0;
            }
            if matches!(
                id,
                ID_OPEN_REPOSITORY
                    | ID_OPEN_RECENT_REPOSITORY
                    | ID_CHOOSE_REPOSITORIES
                    | ID_CREATE_REPOSITORY
                    | ID_CLONE_REPOSITORY
                    | ID_CLOSE_REPOSITORY
            ) {
                match id {
                    ID_OPEN_REPOSITORY => unsafe { open_repository(window, &mut state) },
                    ID_OPEN_RECENT_REPOSITORY => unsafe {
                        open_recent_repository_dialog(window, &mut state)
                    },
                    ID_CHOOSE_REPOSITORIES => unsafe { start_repository_chooser(&mut state) },
                    ID_CREATE_REPOSITORY => unsafe {
                        start_repository_operation(&mut state, false)
                    },
                    ID_CLONE_REPOSITORY => unsafe { start_repository_operation(&mut state, true) },
                    ID_CLOSE_REPOSITORY => unsafe { close_repository(window, &mut state) },
                    _ => {}
                }
                return 0;
            }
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
                        if let Err(error) = unsafe { about_prompt(window, &about_text()) } {
                            set_text(state.status_text, &error.to_string());
                        }
                        return 0;
                    }
                    ID_SHOW_LAST_ERROR => {
                        if let Some(diagnostic) = state.last_diagnostic.clone() {
                            if let Err(error) = unsafe { diagnostic_prompt(window, &diagnostic) } {
                                set_text(state.status_text, &error.to_string());
                            }
                        } else {
                            set_text(state.status_text, "No Git error details are available.");
                        }
                        return 0;
                    }
                    ID_EDIT_UNDO | ID_EDIT_REDO | ID_EDIT_CUT..=ID_EDIT_SELECT_ALL => {
                        unsafe { edit_focused_control(&mut state, id) };
                        return 0;
                    }
                    ID_RESCAN_ALL => {
                        unsafe { refresh_all(&mut state) };
                        return 0;
                    }
                    ID_DIFF_CONTEXT_LESS => {
                        unsafe { change_diff_context(&mut state, false) };
                        return 0;
                    }
                    ID_DIFF_CONTEXT_MORE => {
                        unsafe { change_diff_context(&mut state, true) };
                        return 0;
                    }
                    ID_DIFF_WHOLE_FILE => {
                        unsafe { toggle_diff_whole_file(&mut state) };
                        return 0;
                    }
                    ID_ONLINE_DOCUMENTATION => {
                        match background_command("git")
                            .args(["help", "--web", "git-gui"])
                            .current_dir(state.repository.root())
                            .spawn()
                        {
                            Ok(_) => set_text(state.status_text, "Opened Git GUI documentation."),
                            Err(error) => set_text(state.status_text, &error.to_string()),
                        }
                        return 0;
                    }
                    ID_AMEND_CHECK => {
                        let checked =
                            unsafe { SendMessageW(control, BM_GETCHECK, 0, 0) } == BST_CHECKED;
                        unsafe { SendMessageW(control, BM_SETCHECK, usize::from(!checked), 0) };
                        unsafe { toggle_amend(&mut state) };
                    }
                    ID_CHECK_SPELLING => unsafe { check_spelling(&mut state) },
                    ID_OPEN_SUBMODULE => unsafe { open_selected_submodule(&mut state) },
                    ID_TOGGLE_SUBMODULE => unsafe { toggle_selected_submodule(&mut state) },
                    ID_WORKTREES => unsafe { show_worktrees(&mut state) },
                    ID_STORY_ASSIGNMENT => unsafe { assign_story_to_active_repository(&mut state) },
                    ID_GROUP_BY_STORY => unsafe { toggle_story_grouping(&mut state) },
                    ID_GROUP_BY_REPOSITORY => unsafe { toggle_repository_grouping(&mut state) },
                    ID_EXPAND_ALL_STORIES => unsafe { set_all_tab_groups(&mut state, true) },
                    ID_COLLAPSE_ALL_STORIES => unsafe { set_all_tab_groups(&mut state, false) },
                    ID_TOGGLE_STORY_GROUP => unsafe { toggle_active_story_group(&mut state) },
                    ID_TOGGLE_REPOSITORY_GROUP => unsafe {
                        toggle_active_repository_group(&mut state)
                    },
                    ID_STORY_DETAILS => unsafe { start_story_details_if_needed(&mut state, true) },
                    ID_STORY_REFRESH => unsafe { start_story_details_if_needed(&mut state, true) },
                    ID_REPOSITORY_TAB_LEFT => unsafe { move_active_repository(&mut state, true) },
                    ID_REPOSITORY_TAB_RIGHT => unsafe { move_active_repository(&mut state, false) },
                    ID_NEXT_REPOSITORY => unsafe { cycle_repository(&mut state, true) },
                    ID_PREVIOUS_REPOSITORY => unsafe { cycle_repository(&mut state, false) },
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
                if main_menu_command_has_direct_handler(id) {
                    return 0;
                }
            }
            unsafe { handle_command(&mut state, wparam) };
        }
        WM_NOTIFY => {
            let header = unsafe { &*(lparam as *const NmHdr) };
            if header.code == EN_SELCHANGE
                && header.window_from == unsafe { GetDlgItem(window, i32::from(ID_DIFF)) }
                && let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
            {
                unsafe { update_actions(&mut state) };
                return 0;
            }
            if header.window_from == unsafe { GetDlgItem(window, i32::from(ID_REPOSITORY_TABS)) } {
                if header.code == TTN_GETDISPINFOW {
                    let info = unsafe { &mut *(lparam as *mut NmTooltipDispInfoW) };
                    if let Ok(state) = (unsafe { &*app }).try_borrow()
                        && let Some(repo) = repository_display_indices(&state)
                            .get(header.id_from)
                            .and_then(|index| state.repos.get(*index))
                    {
                        let tooltip = repository_tab_tooltip(repo);
                        let encoded = tooltip.encode_utf16().collect::<Vec<_>>();
                        let count = encoded.len().min(info.text_buffer.len() - 1);
                        info.text_buffer[..count].copy_from_slice(&encoded[..count]);
                        info.text_buffer[count] = 0;
                        info.text = info.text_buffer.as_mut_ptr();
                    }
                    return 0;
                }
                if header.code == TCN_SELCHANGE {
                    const TCM_GETCURSEL: u32 = 0x130b;
                    let selected = unsafe { SendMessageW(header.window_from, TCM_GETCURSEL, 0, 0) };
                    let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                        return 0;
                    };
                    let selected = selected.max(0) as usize;
                    if state.worker.is_some()
                        || state.repository_receiver.is_some()
                        || state.refresh_receiver.is_some()
                        || state.diff_receiver.is_some()
                    {
                        let active_display = repository_display_indices(&state)
                            .iter()
                            .position(|index| *index == state.active_repo)
                            .unwrap_or(0);
                        unsafe { SendMessageW(header.window_from, 0x130c, active_display, 0) };
                        set_text(state.status_text, "Wait for the current Git operation.");
                        return 0;
                    }
                    let Some(selected) = repository_display_indices(&state).get(selected).copied()
                    else {
                        return 0;
                    };
                    if unsafe { switch_repository(&mut state, selected) } {
                        let title = wide(&main_window_title(state.repository.root()));
                        unsafe { SetWindowTextW(window, title.as_ptr()) };
                    }
                    return 0;
                }
            }
        }
        WM_DRAWITEM => {
            let draw = unsafe { &*(lparam as *const DrawItemStruct) };
            if matches!(
                draw.control_id as u16,
                ID_DIFF_PREVIOUS | ID_DIFF_NEXT | ID_DIFF_SIDE_BY_SIDE | ID_DIFF_RENDERER
            ) {
                unsafe { draw_diff_header_button(draw) };
                return 1;
            }
            if draw.control_id as u16 == ID_REPOSITORY_TABS {
                unsafe { draw_repository_tab(draw) };
                return 1;
            }
            if matches!(
                draw.control_id as u16,
                ID_STAGED_LIST | ID_UNSTAGED_LIST | ID_DIFF_GUTTER
            ) {
                let Ok(state) = (unsafe { &*app }).try_borrow() else {
                    unsafe { request_deferred_repaint(window) };
                    return 1;
                };
                match draw.control_id as u16 {
                    ID_DIFF_GUTTER => unsafe { draw_diff_gutter(&state, draw) },
                    _ => unsafe { draw_file_list_item(&state, draw) },
                }
                return 1;
            }
            if draw.control_id as u16 == ID_VIRTUAL_DIFF {
                if let Ok(state) = (unsafe { &*app }).try_borrow() {
                    unsafe { draw_virtual_diff_item(&state, draw) };
                } else {
                    unsafe { request_deferred_repaint(window) };
                }
                return 1;
            }
            if matches!(
                draw.control_id as u16,
                ID_STAGED_LABEL
                    | ID_UNSTAGED_LABEL
                    | ID_DIFF_HEADER_STATUS
                    | ID_DIFF_HEADER_FILE
                    | ID_DIFF_HEADER_PATH
            ) {
                unsafe { draw_colored_header(draw) };
                return 1;
            }
        }
        WM_CTLCOLORSTATIC => {
            if (unsafe { &*app })
                .try_borrow()
                .is_ok_and(|state| lparam as Handle == state.diff_tooltip)
            {
                let dc = wparam as Handle;
                unsafe {
                    SetBkMode(dc, 1);
                    SetTextColor(dc, GetSysColor(23));
                }
                return unsafe { GetSysColorBrush(24) as isize };
            }
            if lparam as Handle == unsafe { GetDlgItem(window, i32::from(ID_REPOSITORY_PATH)) } {
                let dc = wparam as Handle;
                unsafe {
                    SetBkMode(dc, 1);
                    SetTextColor(
                        dc,
                        if high_contrast_enabled() {
                            GetSysColor(18)
                        } else {
                            0x00ff_0000
                        },
                    );
                }
                return unsafe { GetSysColorBrush(15) as isize };
            }
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        WM_INITMENUPOPUP => {
            let menu = wparam as Handle;
            if let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() {
                if menu == state.recent_menu {
                    if let Err(error) = unsafe { rebuild_recent_repository_menu(&mut state) } {
                        set_text(state.status_text, &error.to_string());
                    } else if let Err(error) = unsafe { install_recent_menu_hook(window, menu) } {
                        set_text(
                            state.status_text,
                            &format!("Click-to-pin unavailable: {error}"),
                        );
                    }
                } else {
                    unsafe { sync_menu_popup(&state, menu) };
                }
            }
        }
        WM_EXITMENULOOP => unsafe { remove_recent_menu_hook() },
        WM_APP_PIN_RECENT => {
            if let Ok(state) = (unsafe { &*app }).try_borrow() {
                if let Some(path) = state.recent_repositories.get(wparam) {
                    match unsafe {
                        toggle_recent_menu_pin(state.recent_menu, wparam, path, &|| {
                            background_command("git")
                        })
                    } {
                        Ok(pinned) => set_text(
                            state.status_text,
                            if pinned {
                                "Repository pinned."
                            } else {
                                "Repository unpinned."
                            },
                        ),
                        Err(error) => {
                            set_text(state.status_text, &error.to_string());
                        }
                    }
                    let popup = lparam as Handle;
                    if !popup.is_null() {
                        unsafe { RedrawWindow(popup, null(), null_mut(), 0x0185) };
                    }
                } else {
                    set_text(
                        state.status_text,
                        "Recent repository is no longer available.",
                    );
                }
            }
            return 0;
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
        WM_APP_REPOSITORY => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            unsafe { handle_repository_result(&mut state) };
        }
        WM_APP_REFRESH => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            if wparam == state.refresh_generation as usize {
                unsafe { handle_refresh_result(&mut state) };
            }
        }
        WM_APP_DIFF => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            if wparam == state.diff_generation as usize {
                unsafe { handle_diff_result(&mut state) };
            }
        }
        WM_APP_CLOSE_TAB => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            if let Some(repository_index) = repository_display_indices(&state).get(wparam).copied()
            {
                unsafe { close_repository_at(window, &mut state, repository_index) };
            }
        }
        WM_APP_STORY => {
            let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
                return 0;
            };
            unsafe { handle_story_result(&mut state) };
        }
        WM_APP_GUTTER => {
            if wparam == DIFF_GUTTER_TEXT_CHANGED
                && let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
            {
                state.diff_gutter_lines = if state.diff_side_by_side {
                    vec![String::new(); state.diff_display_lines.len()]
                } else {
                    diff_line_numbers(&get_text(state.diff_view))
                };
            }
            unsafe {
                InvalidateRect(GetDlgItem(window, i32::from(ID_DIFF_GUTTER)), null(), 0);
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
                    persist_win32_session(&state);
                    let maximized = unsafe { IsZoomed(window) } != 0;
                    if maximized {
                        unsafe { ShowWindow(window, 9) };
                    }
                    if unsafe { IsIconic(window) } == 0 {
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
    app.repository_tabs = unsafe {
        create_control(
            window,
            "SysTabControl32",
            "",
            WS_CHILD | WS_TABSTOP | TCS_FOCUSNEVER | TCS_TOOLTIPS | TCS_OWNERDRAWFIXED,
            8,
            0,
            1080,
            28,
            instance,
            ID_REPOSITORY_TABS,
        )
    };
    unsafe {
        SetWindowSubclass(
            app.repository_tabs,
            Some(repository_tab_subclass_proc),
            usize::from(ID_REPOSITORY_TABS),
            0,
        );
    }
    unsafe { rebuild_repository_tabs(app) };
    for (id, text) in [
        (ID_TAB_CONTROLS, "Tabs"),
        (ID_EXPAND_ALL_STORIES, "+"),
        (ID_COLLAPSE_ALL_STORIES, "-"),
        (ID_RESCAN_ALL, "Rescan All"),
    ] {
        unsafe {
            create_control(
                window,
                "BUTTON",
                text,
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | 0x0000_0080,
                8,
                8,
                72,
                28,
                instance,
                id,
            );
        }
    }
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
            WS_CHILD | CBS_DROPDOWNLIST,
            60,
            8,
            300,
            240,
            instance,
            ID_BRANCH_LIST,
        )
    };
    unsafe {
        create_control(
            window,
            "STATIC",
            "",
            WS_CHILD | WS_VISIBLE | SS_ENDELLIPSIS,
            60,
            8,
            300,
            28,
            instance,
            ID_BRANCH_VALUE,
        );
    }
    let repository_path = unsafe {
        create_control(
            window,
            "STATIC",
            &repository_path_text(app.repository.root()),
            WS_CHILD | WS_VISIBLE | SS_NOTIFY | SS_ENDELLIPSIS,
            8,
            34,
            700,
            28,
            instance,
            ID_REPOSITORY_PATH,
        )
    };
    unsafe {
        SetWindowSubclass(
            repository_path,
            Some(repository_path_subclass_proc),
            usize::from(ID_REPOSITORY_PATH),
            0,
        );
    }
    for (id, text, width) in [
        (ID_STORY_TITLE, "", 500),
        (ID_STORY_DETAILS, "Details", 72),
        (ID_STORY_REFRESH, "Refresh", 72),
    ] {
        unsafe {
            create_control(
                window,
                if id == ID_STORY_TITLE {
                    "STATIC"
                } else {
                    "BUTTON"
                },
                text,
                WS_CHILD | WS_TABSTOP,
                8,
                8,
                width,
                28,
                instance,
                id,
            );
        }
    }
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
        (ID_PUSH_DIALOG, "Push", 410, 68),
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
            WS_CHILD | WS_VISIBLE | SS_OWNERDRAW,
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
                | WS_VSCROLL
                | WS_HSCROLL
                | WS_TABSTOP
                | LBS_NOTIFY
                | LBS_EXTENDEDSEL
                | LBS_NOINTEGRALHEIGHT
                | LBS_NODATA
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
            WS_CHILD | WS_VISIBLE | SS_OWNERDRAW,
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
                | WS_VSCROLL
                | WS_HSCROLL
                | WS_TABSTOP
                | LBS_NOTIFY
                | LBS_EXTENDEDSEL
                | LBS_NOINTEGRALHEIGHT
                | LBS_NODATA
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
                | WS_VSCROLL
                | WS_HSCROLL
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
    app.virtual_diff = unsafe {
        create_control(
            window,
            "LISTBOX",
            "",
            WS_CHILD
                | WS_VSCROLL
                | WS_HSCROLL
                | WS_TABSTOP
                | LBS_NOTIFY
                | LBS_EXTENDEDSEL
                | LBS_NOINTEGRALHEIGHT
                | LBS_NODATA
                | LBS_OWNERDRAWFIXED,
            356,
            288,
            1320,
            366,
            instance,
            ID_VIRTUAL_DIFF,
        )
    };
    unsafe { SendMessageW(app.diff_view, EM_EXLIMITTEXT, 0, 16 * 1024 * 1024) };
    // Like Tk's `-wrap none`: one display line per diff line keeps the gutter aligned.
    const EM_SETTARGETDEVICE: u32 = 0x0448;
    unsafe { SendMessageW(app.diff_view, EM_SETTARGETDEVICE, 0, 1) };
    // Owner-drawn so each number is painted at its diff line's exact pixel position.
    let gutter = unsafe {
        create_control(
            window,
            "STATIC",
            "",
            WS_CHILD | WS_VISIBLE | SS_OWNERDRAW,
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
        SetWindowSubclass(
            gutter,
            Some(diff_gutter_subclass_proc),
            usize::from(ID_DIFF_GUTTER),
            0,
        );
        SetWindowSubclass(
            app.virtual_diff,
            Some(virtual_diff_subclass_proc),
            usize::from(ID_VIRTUAL_DIFF),
            0,
        );
        register_diff_accessibility(app.diff_view, app.virtual_diff);
    }
    app.diff_tooltip = unsafe {
        CreateWindowExW(
            0x0000_0088,
            wide("STATIC").as_ptr(),
            wide("").as_ptr(),
            0x8000_0000 | WS_BORDER,
            0,
            0,
            1,
            1,
            window,
            null_mut(),
            instance,
            null_mut(),
        )
    };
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
        (ID_DIFF_HEADER_STATUS, "", 356, 180),
        (ID_DIFF_HEADER_FILE, "", 536, 44),
        (ID_DIFF_HEADER_PATH, "", 400, 400),
        (ID_DIFF_NEXT, "Next Change", 810, 100),
        (ID_DIFF_PREVIOUS, "Previous Change", 704, 100),
        (ID_DIFF_SIDE_BY_SIDE, "Side by Side", 598, 100),
        (ID_DIFF_RENDERER, "Renderer: Auto", 492, 100),
    ] {
        let class = if matches!(
            id,
            ID_DIFF_NEXT | ID_DIFF_PREVIOUS | ID_DIFF_SIDE_BY_SIDE | ID_DIFF_RENDERER
        ) {
            "BUTTON"
        } else {
            "STATIC"
        };
        let style = if class == "BUTTON" {
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW
        } else if id == ID_DIFF_HEADER_PATH {
            WS_CHILD | WS_VISIBLE | SS_NOTIFY | SS_OWNERDRAW
        } else {
            WS_CHILD | WS_VISIBLE | SS_OWNERDRAW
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
        }

        unsafe extern "system" fn diff_header_subclass_proc(
            window: Handle,
            message: u32,
            wparam: usize,
            lparam: isize,
            _subclass_id: usize,
            _reference_data: usize,
        ) -> isize {
            if message == 0x0020 {
                let cursor = unsafe { LoadCursorW(null_mut(), 32649 as *const u16) };
                if !cursor.is_null() {
                    unsafe { SetCursor(cursor) };
                    return 1;
                }
            }
            if message == WM_LBUTTONUP {
                let parent = unsafe { GetParent(window) };
                let app = unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) } as *mut RefCell<App>;
                if !app.is_null()
                    && let Ok(state) = (unsafe { &*app }).try_borrow_mut()
                {
                    unsafe { open_selected_file(&state) };
                    return 0;
                }
            }
            if matches!(message, WM_MBUTTONUP | WM_MBUTTONDBLCLK) {
                let parent = unsafe { GetParent(window) };

                let app = unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) } as *mut RefCell<App>;
                if !app.is_null()
                    && let Ok(state) = (unsafe { &*app }).try_borrow()
                {
                    unsafe { copy_selected_file_path(&state, message == WM_MBUTTONDBLCLK) };
                    return 0;
                }
            }
            if message == 0x0204 {
                let parent = unsafe { GetParent(window) };
                let app = unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) } as *mut RefCell<App>;
                if !app.is_null()
                    && let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
                {
                    let mut point = Point {
                        x: lparam as u16 as i16 as i32,
                        y: ((lparam as u64 >> 16) as u16 as i16) as i32,
                    };
                    unsafe { ClientToScreen(window, &mut point) };
                    unsafe {
                        show_diff_header_menu(parent, &mut state, point.x, point.y);
                    }
                    return 0;
                }
            }
            unsafe { DefSubclassProc(window, message, wparam, lparam) }
        }
    }
    let _refresh = unsafe {
        create_control(
            window,
            "BUTTON",
            "Rescan",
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
    let _check_spelling = unsafe {
        create_control(
            window,
            "BUTTON",
            "Check Spelling",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            612,
            600,
            116,
            28,
            instance,
            ID_CHECK_SPELLING,
        )
    };
    app.commit_message = unsafe {
        create_control(
            window,
            "RICHEDIT50W",
            "",
            WS_CHILD
                | WS_VISIBLE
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

    (app.tool_menu, app.recent_menu) = unsafe { create_main_menu(window) };
    if let Err(error) = unsafe { rebuild_recent_repository_menu(app) } {
        set_text(app.status_text, &error.to_string());
    }
    for id in MENU_ONLY_CONTROLS
        .into_iter()
        .chain(CONFLICT_CONTROLS)
        .chain(COMPACT_MENU_CONTROLS)
        .chain(INTERNAL_TOOLBAR_CONTROLS)
        .chain([
            ID_HISTORY_LABEL,
            ID_HISTORY_LIST,
            ID_STORY_TITLE,
            ID_STORY_DETAILS,
            ID_STORY_REFRESH,
        ])
    {
        if !matches!(id, ID_BRANCH_LABEL) {
            unsafe { ShowWindow(control_by_id(app, id), 0) };
        }
    }
    unsafe { apply_app_fonts(app) };
    if !app.citool && !app.repo().commit_draft.is_empty() {
        set_multiline_text(app.commit_message, &app.repo().commit_draft);
        unsafe { style_commit_message(app) };
        unsafe {
            SendMessageW(
                app.amend_check,
                BM_SETCHECK,
                usize::from(app.repo().amend_draft),
                0,
            );
        }
    }
    unsafe { refresh(app) };
    persist_win32_session(app);
    if !app.citool_amend && unsafe { GetWindowTextLengthW(app.commit_message) } == 0 {
        match app.repository.load_commit_draft_backup() {
            Ok(Some(message)) => {
                set_multiline_text(app.commit_message, &message);
                unsafe { style_commit_message(app) };
                unsafe { relayout(app) };
            }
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

fn diff_hunk_range(value: &str, prefix: char) -> Option<(usize, usize)> {
    let range = value.strip_prefix(prefix)?;
    let (start, count) = range.split_once(',').unwrap_or((range, "1"));
    Some((start.parse().ok()?, count.parse().ok()?))
}

fn diff_hunk_range_description(start: usize, count: usize) -> String {
    if count == 0 {
        format!("no lines at position {start}")
    } else if count == 1 {
        format!("line {start}")
    } else {
        format!("lines {start} through {}", start + count - 1)
    }
}

fn diff_hunk_tooltip(header: &str) -> Option<String> {
    let (ranges, context) = header.strip_prefix("@@ ")?.split_once(" @@")?;
    let mut ranges = ranges.split_whitespace();
    let old = diff_hunk_range(ranges.next()?, '-')?;
    let new = diff_hunk_range(ranges.next()?, '+')?;
    if ranges.next().is_some() {
        return None;
    }
    let mut tooltip = format!(
        "Original file: {}.\nUpdated file: {}.",
        diff_hunk_range_description(old.0, old.1),
        diff_hunk_range_description(new.0, new.1)
    );
    if !context.trim().is_empty() {
        tooltip.push_str(&format!("\nContext: {}", context.trim()));
    }
    Some(tooltip)
}

unsafe fn hide_diff_hunk_tooltip(app: &mut App) {
    let Some(_) = app.diff_tooltip_line.take() else {
        return;
    };
    if !app.diff_tooltip.is_null() {
        unsafe { ShowWindow(app.diff_tooltip, 0) };
    }
}

unsafe fn show_diff_hunk_tooltip(
    app: &mut App,
    anchor: Handle,
    client: Point,
    line: isize,
    header: &str,
) {
    let Some(text) = diff_hunk_tooltip(header) else {
        unsafe { hide_diff_hunk_tooltip(app) };
        return;
    };
    if app.diff_tooltip.is_null() {
        return;
    }
    if app.diff_tooltip_line != Some(line) {
        set_text(app.diff_tooltip, &text);
        app.diff_tooltip_line = Some(line);
    }
    let mut position = client;
    unsafe { ClientToScreen(anchor, &mut position) };
    let width = 380;
    let height = if text.contains("\nContext:") { 64 } else { 50 };
    let x = position.x + 14;
    let y = position.y + 18;
    unsafe {
        SetWindowPos(
            app.diff_tooltip,
            (-1isize) as Handle,
            x,
            y,
            width,
            height,
            0x0050,
        );
        InvalidateRect(app.diff_tooltip, null(), 1);
        UpdateWindow(app.diff_tooltip);
    }
}

unsafe fn diff_hunk_tooltip_at_mouse(app: &mut App, lparam: isize) {
    const EM_CHARFROMPOS: u32 = 0x00d7;
    const EM_GETLINE: u32 = 0x00c4;
    const EM_LINEFROMCHAR: u32 = 0x00c9;
    const TME_LEAVE: u32 = 0x0000_0002;
    let point = Point {
        x: lparam as u16 as i16 as i32,
        y: ((lparam as u64 >> 16) as u16 as i16) as i32,
    };
    let mut tracking = TrackMouseEvent {
        size: std::mem::size_of::<TrackMouseEvent>() as u32,
        flags: TME_LEAVE,
        track: app.diff_view,
        hover_time: 0,
    };
    unsafe { TrackMouseEvent(&mut tracking) };
    let position = unsafe {
        SendMessageW(
            app.diff_view,
            EM_CHARFROMPOS,
            0,
            &point as *const Point as isize,
        )
    };
    if position < 0 {
        unsafe { hide_diff_hunk_tooltip(app) };
        return;
    }
    let line = unsafe { SendMessageW(app.diff_view, EM_LINEFROMCHAR, position as usize, 0) };
    let mut buffer = vec![0u16; 1024];
    buffer[0] = buffer.len() as u16;
    let length = unsafe {
        SendMessageW(
            app.diff_view,
            EM_GETLINE,
            line.max(0) as usize,
            buffer.as_mut_ptr() as isize,
        )
    }
    .max(0) as usize;
    let header = String::from_utf16_lossy(&buffer[..length.min(buffer.len())]);
    if header.starts_with("@@ ") {
        unsafe { show_diff_hunk_tooltip(app, app.diff_view, point, line, &header) };
    } else {
        unsafe { hide_diff_hunk_tooltip(app) };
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
    let parent = unsafe { GetParent(window) };
    match message {
        WM_NCDESTROY => unsafe { clear_diff_accessibility(window) },
        WM_SETTEXT => {
            let app = unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) } as *mut RefCell<App>;
            if !app.is_null()
                && let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
            {
                unsafe { hide_diff_hunk_tooltip(&mut state) };
            }
            unsafe { PostMessageW(parent, WM_APP_GUTTER, DIFF_GUTTER_TEXT_CHANGED, 0) };
        }
        WM_MOUSEMOVE => {
            let app = unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) } as *mut RefCell<App>;
            if !app.is_null()
                && let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
            {
                unsafe { diff_hunk_tooltip_at_mouse(&mut state, lparam) };
            }
        }
        0x02a3 => {
            let app = unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) } as *mut RefCell<App>;
            if !app.is_null()
                && let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
            {
                unsafe { hide_diff_hunk_tooltip(&mut state) };
            }
        }
        // Every scroll repaints the diff, so repainting the gutter here tracks it exactly.
        WM_PAINT => unsafe {
            InvalidateRect(GetDlgItem(parent, i32::from(ID_DIFF_GUTTER)), null(), 0);
        },
        _ => {}
    }
    result
}

/// Scrolls the diff when the wheel is used over the gutter, like Tcl's `ui_diff_ln`.
unsafe extern "system" fn diff_gutter_subclass_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
    _subclass_id: usize,
    _reference_data: usize,
) -> isize {
    if message == 0x020a {
        let diff = unsafe { GetDlgItem(GetParent(window), i32::from(ID_DIFF)) };
        if !diff.is_null() {
            return unsafe { SendMessageW(diff, message, wparam, lparam) };
        }
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

unsafe extern "system" fn virtual_diff_subclass_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
    _subclass_id: usize,
    _reference_data: usize,
) -> isize {
    const LB_GETTEXT: u32 = 0x0189;
    const LB_GETTEXTLEN: u32 = 0x018a;
    const TME_LEAVE: u32 = 0x0000_0002;
    let parent = unsafe { GetParent(window) };
    let app = unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) } as *mut RefCell<App>;
    if message == WM_NCDESTROY {
        unsafe { clear_diff_accessibility(window) };
    }
    if message == 0x0113
        && !app.is_null()
        && let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
    {
        let Some((x, y)) = state.virtual_diff_drag_point else {
            return 0;
        };
        let point = Point { x, y };
        let item_height = unsafe { SendMessageW(window, LB_GETITEMHEIGHT, 0, 0) }.max(1) as i32;
        let mut client = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe { GetClientRect(window, &mut client) };
        let scroll = if point.y < item_height {
            -1
        } else if point.y >= client.bottom - item_height {
            1
        } else {
            0
        };
        if scroll != 0 {
            let top = unsafe { SendMessageW(window, LB_GETTOPINDEX, 0, 0) }.max(0) as usize;
            let next = if scroll < 0 {
                top.saturating_sub(1)
            } else {
                top.saturating_add(1)
            };
            unsafe { SendMessageW(window, LB_SETTOPINDEX, next, 0) };
            if let Some(caret) = unsafe {
                virtual_text_position_at(&state, (point.x, point.y.clamp(0, client.bottom)))
            } && let Some(selection) = state.virtual_diff_text_selection.as_mut()
            {
                selection.caret = caret;
                unsafe { InvalidateRect(window, null(), 1) };
            }
        }
        return 0;
    }
    if message == 0x0203
        && !app.is_null()
        && let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
        && let Some(position) = unsafe { virtual_text_position_at(&state, mouse_position(lparam)) }
        && let Some(line) = state.virtual_diff_lines.get(position.row)
    {
        let now = unsafe { GetMessageTime() };
        let repeat =
            state
                .virtual_diff_last_double_click
                .is_some_and(|(previous, previous_position)| {
                    now.wrapping_sub(previous).unsigned_abs() <= unsafe { GetDoubleClickTime() }
                        && previous_position.row == position.row
                        && previous_position.byte.abs_diff(position.byte) <= line.text.len().min(2)
                });
        let (start, end) = if repeat {
            (0, line.text.len())
        } else {
            virtual_text_word_range(&line.text, position.byte)
        };
        unsafe {
            SetFocus(window);
            SendMessageW(window, LB_SETSEL, 0, -1);
            SendMessageW(window, LB_SETCURSEL, position.row, 0);
            SendMessageW(window, LB_SETSEL, 1, position.row as isize);
            InvalidateRect(window, null(), 1);
        }
        state.virtual_diff_text_selection = Some(VirtualTextSelection {
            anchor: VirtualTextPosition {
                row: position.row,
                byte: start,
            },
            caret: VirtualTextPosition {
                row: position.row,
                byte: end,
            },
            dragging: false,
        });
        state.virtual_diff_last_double_click = Some((now, position));
        state.virtual_diff_pending_mouse = None;
        state.virtual_diff_drag_point = None;
        unsafe { KillTimer(window, 1) };
        return 0;
    }
    if message == 0x020a && unsafe { GetKeyState(VK_SHIFT) } < 0 {
        let delta = ((wparam >> 16) as u16 as i16) as i32;
        let direction = if delta > 0 { 0 } else { 1 };
        let steps = (delta.unsigned_abs() / 120).max(1) as i32;
        unsafe {
            for _ in 0..steps {
                SendMessageW(window, 0x0114, direction, 0);
            }
        }
        return 0;
    }
    if message == WM_KEYDOWN
        && matches!(
            wparam,
            VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT
        )
        && unsafe { GetKeyState(VK_SHIFT) } < 0
        && !app.is_null()
        && let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
    {
        let current_row = unsafe { SendMessageW(window, LB_GETCURSEL, 0, 0) }.max(0) as usize;
        let current = state.virtual_diff_text_selection.map_or(
            VirtualTextPosition {
                row: current_row,
                byte: 0,
            },
            |selection| selection.caret,
        );
        let anchor = state
            .virtual_diff_text_selection
            .map_or(current, |selection| selection.anchor);
        let caret = virtual_text_move_extended(
            &state.virtual_diff_lines,
            current,
            wparam,
            unsafe { GetKeyState(VK_CONTROL) } < 0,
            unsafe { virtual_diff_visible_rows(window) },
        );
        unsafe {
            SendMessageW(window, LB_SETSEL, 0, -1);
            SendMessageW(window, LB_SETCURSEL, caret.row, 0);
            SendMessageW(window, LB_SETSEL, 1, caret.row as isize);
            virtual_diff_scroll_row_into_view(window, caret.row);
            InvalidateRect(window, null(), 1);
        }
        state.virtual_diff_text_selection = Some(VirtualTextSelection {
            anchor,
            caret,
            dragging: false,
        });
        return 0;
    }
    if message == WM_KEYDOWN
        && matches!(wparam, VK_LEFT | VK_RIGHT | VK_HOME | VK_END)
        && unsafe { GetKeyState(VK_CONTROL) } < 0
        && !app.is_null()
        && let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
    {
        let current_row = unsafe { SendMessageW(window, LB_GETCURSEL, 0, 0) }.max(0) as usize;
        let current = state.virtual_diff_text_selection.map_or(
            VirtualTextPosition {
                row: current_row,
                byte: 0,
            },
            |selection| selection.caret,
        );
        let caret =
            virtual_text_move_extended(&state.virtual_diff_lines, current, wparam, true, unsafe {
                virtual_diff_visible_rows(window)
            });
        unsafe {
            SendMessageW(window, LB_SETSEL, 0, -1);
            SendMessageW(window, LB_SETCURSEL, caret.row, 0);
            SendMessageW(window, LB_SETSEL, 1, caret.row as isize);
            virtual_diff_scroll_row_into_view(window, caret.row);
            InvalidateRect(window, null(), 1);
        }
        state.virtual_diff_text_selection = Some(VirtualTextSelection {
            anchor: caret,
            caret,
            dragging: false,
        });
        return 0;
    }
    if message == WM_KEYDOWN
        && matches!(
            wparam,
            VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN | VK_HOME | VK_END
        )
        && !app.is_null()
        && let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
        && state.virtual_diff_text_selection.take().is_some()
    {
        unsafe { InvalidateRect(window, null(), 1) };
    }
    if message == WM_KEYDOWN && wparam == VK_ESCAPE && !app.is_null() {
        if let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
            && (state.virtual_diff_text_selection.take().is_some()
                || state.virtual_diff_pending_mouse.take().is_some())
        {
            unsafe { InvalidateRect(window, null(), 1) };
            return 0;
        }
    }
    if matches!(message, LB_GETTEXT | LB_GETTEXTLEN)
        && !app.is_null()
        && let Ok(state) = (unsafe { &*app }).try_borrow()
        && let Some(line) = state.virtual_diff_lines.get(wparam)
    {
        let row_selected = unsafe { SendMessageW(window, LB_GETSEL, wparam, 0) } > 0;
        let text_selected = state
            .virtual_diff_text_selection
            .is_some_and(|selection| virtual_text_selection_contains_row(selection, wparam));
        let text = virtual_diff_accessible_text_with_selection(line, row_selected, text_selected);
        let wide = wide(&text);
        if message == LB_GETTEXTLEN {
            return wide.len().saturating_sub(1) as isize;
        }
        if lparam != 0 {
            let capacity = wide.len().saturating_sub(1);
            let destination = lparam as *mut u16;
            unsafe { std::ptr::copy_nonoverlapping(wide.as_ptr(), destination, capacity + 1) };
            return capacity as isize;
        }
        return -1;
    }
    if matches!(message, WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP) && !app.is_null() {
        let mut state = (unsafe { &*app }).try_borrow_mut().ok();
        if let Some(state) = state.as_mut() {
            let control_down = unsafe { GetKeyState(VK_CONTROL) } < 0;
            let shift_down = unsafe { GetKeyState(VK_SHIFT) } < 0;
            let dragging = state
                .virtual_diff_text_selection
                .is_some_and(|selection| selection.dragging);
            if message == WM_LBUTTONDOWN
                && (control_down || (shift_down && state.virtual_diff_text_selection.is_some()))
            {
                if let Some(position) =
                    unsafe { virtual_text_position_at(state, mouse_position(lparam)) }
                {
                    let anchor = if control_down {
                        position
                    } else {
                        state
                            .virtual_diff_text_selection
                            .map_or(position, |selection| selection.anchor)
                    };
                    unsafe {
                        SetFocus(window);
                        SendMessageW(window, LB_SETSEL, 0, -1);
                        SendMessageW(window, LB_SETCURSEL, position.row, 0);
                        SetCapture(window);
                        SetTimer(window, 1, 40, null());
                        InvalidateRect(window, null(), 1);
                    }
                    state.virtual_diff_drag_point = Some(mouse_position(lparam));
                    state.virtual_diff_text_selection = Some(VirtualTextSelection {
                        anchor,
                        caret: position,
                        dragging: true,
                    });
                    state.virtual_diff_pending_mouse = None;
                    return 0;
                }
            } else if message == WM_LBUTTONDOWN
                && !control_down
                && !shift_down
                && let Some(position) =
                    unsafe { virtual_text_position_at(state, mouse_position(lparam)) }
            {
                unsafe {
                    SetFocus(window);
                    SetCapture(window);
                    SetTimer(window, 1, 40, null());
                }
                state.virtual_diff_drag_point = Some(mouse_position(lparam));
                state.virtual_diff_pending_mouse = Some(position);
                state.virtual_diff_text_selection = None;
                return 0;
            } else if message == WM_MOUSEMOVE
                && state.virtual_diff_pending_mouse.is_some()
                && !dragging
            {
                state.virtual_diff_drag_point = Some(mouse_position(lparam));
                if let Some(position) =
                    unsafe { virtual_text_position_at(state, mouse_position(lparam)) }
                    && let Some(anchor) = state.virtual_diff_pending_mouse
                    && anchor != position
                {
                    state.virtual_diff_pending_mouse = None;
                    unsafe {
                        SendMessageW(window, LB_SETSEL, 0, -1);
                        SendMessageW(window, LB_SETCURSEL, position.row, 0);
                        InvalidateRect(window, null(), 1);
                    }
                    state.virtual_diff_text_selection = Some(VirtualTextSelection {
                        anchor,
                        caret: position,
                        dragging: true,
                    });
                    return 0;
                }
            } else if message == WM_MOUSEMOVE && dragging {
                state.virtual_diff_drag_point = Some(mouse_position(lparam));
                if let Some(position) =
                    unsafe { virtual_text_position_at(state, mouse_position(lparam)) }
                    && state
                        .virtual_diff_text_selection
                        .is_some_and(|selection| selection.caret != position)
                {
                    if let Some(selection) = state.virtual_diff_text_selection.as_mut() {
                        selection.caret = position;
                    }
                    unsafe { InvalidateRect(window, null(), 1) };
                }
                return 0;
            } else if message == WM_LBUTTONUP && dragging {
                if let Some(position) =
                    unsafe { virtual_text_position_at(state, mouse_position(lparam)) }
                    && let Some(selection) = state.virtual_diff_text_selection.as_mut()
                {
                    selection.caret = position;
                    selection.dragging = false;
                }
                state.virtual_diff_pending_mouse = None;
                state.virtual_diff_drag_point = None;
                unsafe {
                    KillTimer(window, 1);
                    ReleaseCapture();
                    InvalidateRect(window, null(), 1);
                }
                return 0;
            } else if message == WM_LBUTTONUP
                && let Some(position) = state.virtual_diff_pending_mouse.take()
            {
                state.virtual_diff_drag_point = None;
                unsafe {
                    KillTimer(window, 1);
                    ReleaseCapture();
                    SendMessageW(window, LB_SETSEL, 0, -1);
                    SendMessageW(window, LB_SETCURSEL, position.row, 0);
                    SendMessageW(window, LB_SETSEL, 1, position.row as isize);
                    InvalidateRect(window, null(), 1);
                }
                return 0;
            } else if message == WM_LBUTTONDOWN && state.virtual_diff_text_selection.is_some() {
                state.virtual_diff_pending_mouse = None;
                state.virtual_diff_drag_point = None;
                unsafe { KillTimer(window, 1) };
                state.virtual_diff_text_selection = None;
                unsafe { InvalidateRect(window, null(), 1) };
            }
        }
    }
    let result = unsafe { DefSubclassProc(window, message, wparam, lparam) };
    if matches!(message, WM_MOUSEMOVE | 0x02a3) {
        if app.is_null() {
            return result;
        }
        let Ok(mut state) = (unsafe { &*app }).try_borrow_mut() else {
            return result;
        };
        if message == 0x02a3 {
            unsafe { hide_diff_hunk_tooltip(&mut state) };
            return result;
        }
        let (x, y) = mouse_position(lparam);
        let point = Point { x, y };
        let mut tracking = TrackMouseEvent {
            size: std::mem::size_of::<TrackMouseEvent>() as u32,
            flags: TME_LEAVE,
            track: window,
            hover_time: 0,
        };
        unsafe { TrackMouseEvent(&mut tracking) };
        let packed = (point.x as u16 as usize) | ((point.y as u16 as usize) << 16);
        let result = unsafe { SendMessageW(window, LB_ITEMFROMPOINT, packed, 0) } as isize;
        let row = result as u32 & 0xffff;
        if result >= 0
            && (result as u32 & 0x1_0000) == 0
            && let Some(header) = state
                .virtual_diff_lines
                .get(row as usize)
                .map(|line| line.text.clone())
                .filter(|text| text.starts_with("@@ "))
        {
            unsafe { show_diff_hunk_tooltip(&mut state, window, point, row as isize, &header) };
        } else {
            unsafe { hide_diff_hunk_tooltip(&mut state) };
        }
    }
    result
}

unsafe fn virtual_text_position_at(app: &App, (x, y): (i32, i32)) -> Option<VirtualTextPosition> {
    let packed = (x as u16 as usize) | ((y as u16 as usize) << 16);
    let result = unsafe { SendMessageW(app.virtual_diff, LB_ITEMFROMPOINT, packed, 0) } as isize;
    if result < 0 || (result as u32 & 0x1_0000) != 0 {
        return None;
    }
    let row = (result as u32 & 0xffff) as usize;
    let line = app.virtual_diff_lines.get(row)?;
    const SB_HORZ: i32 = 0;
    let horizontal = unsafe { GetScrollPos(app.virtual_diff, SB_HORZ) };
    let dc = unsafe { GetDC(app.virtual_diff) };
    if dc.is_null() {
        return Some(VirtualTextPosition { row, byte: 0 });
    }
    let font = app.fonts.as_ref().map_or(null_mut(), |fonts| fonts.diff);
    let previous = (!font.is_null()).then(|| unsafe { SelectObject(dc, font) });
    let text_x = if app.diff_side_by_side {
        5 - horizontal
    } else {
        let gutter =
            unsafe { virtual_diff_gutter_width_for_dc(dc, GetDpiForWindow(app.virtual_diff)) };
        gutter - horizontal
    };
    let target = (x - text_x).max(0);
    let tabs = unsafe { VirtualDiffTabs::for_dc(dc, text_x, app.diff_tab_size) };
    let mut closest = (0usize, i32::MAX);
    for byte in line
        .text
        .char_indices()
        .map(|(index, _)| index)
        .chain(std::iter::once(line.text.len()))
    {
        let prefix = wide(&line.text[..byte]);
        let width = unsafe { tabs.extent(dc, &prefix) };
        let distance = width.abs_diff(target) as i32;
        if distance < closest.1 {
            closest = (byte, distance);
        }
        if width >= target {
            break;
        }
    }
    if let Some(previous) = previous {
        unsafe { SelectObject(dc, previous) };
    }
    unsafe { ReleaseDC(app.virtual_diff, dc) };
    Some(VirtualTextPosition {
        row,
        byte: closest.0,
    })
}

unsafe fn virtual_diff_visible_rows(window: Handle) -> usize {
    let item_height = unsafe { SendMessageW(window, LB_GETITEMHEIGHT, 0, 0) }.max(1) as i32;
    let mut client = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetClientRect(window, &mut client) } == 0 {
        1
    } else {
        ((client.bottom - client.top) / item_height).max(1) as usize
    }
}

unsafe fn virtual_diff_scroll_row_into_view(window: Handle, row: usize) {
    let top = unsafe { SendMessageW(window, LB_GETTOPINDEX, 0, 0) }.max(0) as usize;
    let visible_rows = unsafe { virtual_diff_visible_rows(window) };
    let next_top = if row < top {
        row
    } else if row >= top.saturating_add(visible_rows) {
        row.saturating_sub(visible_rows.saturating_sub(1))
    } else {
        return;
    };
    unsafe { SendMessageW(window, LB_SETTOPINDEX, next_top, 0) };
}

#[cfg(test)]
fn virtual_text_move(
    lines: &[VirtualDiffLine],
    position: VirtualTextPosition,
    key: usize,
) -> VirtualTextPosition {
    virtual_text_move_extended(lines, position, key, false, 1)
}

fn virtual_text_move_extended(
    lines: &[VirtualDiffLine],
    position: VirtualTextPosition,
    key: usize,
    control: bool,
    visible_rows: usize,
) -> VirtualTextPosition {
    let Some(line) = lines.get(position.row) else {
        return VirtualTextPosition { row: 0, byte: 0 };
    };
    let byte = position.byte.min(line.text.len());
    let byte = if line.text.is_char_boundary(byte) {
        byte
    } else {
        line.text[..byte]
            .char_indices()
            .last()
            .map_or(0, |(index, _)| index)
    };
    let same_row = |byte| VirtualTextPosition {
        row: position.row,
        byte,
    };
    match key {
        VK_LEFT => {
            if control {
                let mut target = byte;
                while target > 0
                    && line.text[..target]
                        .chars()
                        .next_back()
                        .is_some_and(char::is_whitespace)
                {
                    target -= line.text[..target]
                        .chars()
                        .next_back()
                        .map_or(0, char::len_utf8);
                }
                while target > 0
                    && line.text[..target]
                        .chars()
                        .next_back()
                        .is_some_and(|character| character.is_alphanumeric() || character == '_')
                {
                    target -= line.text[..target]
                        .chars()
                        .next_back()
                        .map_or(0, char::len_utf8);
                }
                if target != byte {
                    return same_row(target);
                }
            }
            if byte > 0 {
                return same_row(
                    line.text[..byte]
                        .char_indices()
                        .next_back()
                        .map_or(0, |(index, _)| index),
                );
            }
            position
                .row
                .checked_sub(1)
                .and_then(|row| lines.get(row).map(|line| (row, line.text.len())))
                .map_or(position, |(row, byte)| VirtualTextPosition { row, byte })
        }
        VK_RIGHT => {
            if control {
                let mut target = byte;
                while let Some(character) = line.text[target..].chars().next()
                    && (character.is_alphanumeric() || character == '_')
                {
                    target += character.len_utf8();
                }
                while let Some(character) = line.text[target..].chars().next()
                    && character.is_whitespace()
                {
                    target += character.len_utf8();
                }
                if target != byte {
                    return same_row(target);
                }
            }
            if byte < line.text.len() {
                let next = line.text[byte..]
                    .chars()
                    .next()
                    .map_or(line.text.len(), |character| byte + character.len_utf8());
                return same_row(next);
            }
            lines
                .get(position.row + 1)
                .map_or(position, |_| VirtualTextPosition {
                    row: position.row + 1,
                    byte: 0,
                })
        }
        VK_UP => {
            let column = line.text[..byte].chars().count();
            position
                .row
                .checked_sub(1)
                .and_then(|row| lines.get(row).map(|line| (row, line)))
                .map_or(position, |(row, line)| VirtualTextPosition {
                    row,
                    byte: line
                        .text
                        .char_indices()
                        .nth(column)
                        .map_or(line.text.len(), |(index, _)| index),
                })
        }
        VK_DOWN => {
            let column = line.text[..byte].chars().count();
            lines
                .get(position.row + 1)
                .map_or(position, |line| VirtualTextPosition {
                    row: position.row + 1,
                    byte: line
                        .text
                        .char_indices()
                        .nth(column)
                        .map_or(line.text.len(), |(index, _)| index),
                })
        }
        VK_HOME => {
            if control {
                VirtualTextPosition { row: 0, byte: 0 }
            } else {
                same_row(0)
            }
        }
        VK_END => {
            if control {
                lines.last().map_or(position, |last| VirtualTextPosition {
                    row: lines.len().saturating_sub(1),
                    byte: last.text.len(),
                })
            } else {
                same_row(line.text.len())
            }
        }
        VK_PRIOR => virtual_text_position_at_row(
            lines,
            position.row.saturating_sub(visible_rows),
            byte,
            line,
        ),
        VK_NEXT => virtual_text_position_at_row(
            lines,
            position.row.saturating_add(visible_rows),
            byte,
            line,
        ),
        _ => position,
    }
}

fn virtual_text_position_at_row(
    lines: &[VirtualDiffLine],
    row: usize,
    byte: usize,
    current_line: &VirtualDiffLine,
) -> VirtualTextPosition {
    let column = current_line.text[..byte.min(current_line.text.len())]
        .chars()
        .count();
    lines.get(row).map_or_else(
        || VirtualTextPosition {
            row: lines.len().saturating_sub(1),
            byte: lines.last().map_or(0, |line| line.text.len()),
        },
        |line| VirtualTextPosition {
            row,
            byte: line
                .text
                .char_indices()
                .nth(column)
                .map_or(line.text.len(), |(index, _)| index),
        },
    )
}

#[cfg(test)]
fn virtual_diff_accessible_text(line: &VirtualDiffLine) -> String {
    virtual_diff_accessible_text_with_selection(line, false, false)
}

fn virtual_diff_accessible_text_with_selection(
    line: &VirtualDiffLine,
    row_selected: bool,
    text_selected: bool,
) -> String {
    let kind = match (line.style, line.right_style) {
        (Some(DiffLineStyle::Hunk), _) => "Hunk",
        (Some(DiffLineStyle::Removal), Some(DiffLineStyle::Addition)) => "Replacement",
        (Some(DiffLineStyle::Removal), _) => "Removed",
        (_, Some(DiffLineStyle::Addition)) => "Added",
        _ => "Context",
    };
    let mut text = match (line.old_source_line, line.new_source_line) {
        (Some(old), Some(new)) if old != new => {
            format!(
                "{kind}: source lines {} and {}: {}",
                old + 1,
                new + 1,
                line.text
            )
        }
        (Some(old), _) => format!("{kind}: source line {}: {}", old + 1, line.text),
        (_, Some(new)) => format!("{kind}: source line {}: {}", new + 1, line.text),
        _ => format!("{kind}: {}", line.text),
    };
    if text_selected {
        text.push_str(" Text selection.");
    } else if row_selected {
        text.push_str(" Selected for staging.");
    }
    text
}

fn virtual_text_selection_contains_row(selection: VirtualTextSelection, row: usize) -> bool {
    selection.anchor != selection.caret
        && row >= selection.anchor.row.min(selection.caret.row)
        && row <= selection.anchor.row.max(selection.caret.row)
}

fn virtual_text_word_range(text: &str, byte: usize) -> (usize, usize) {
    let mut caret = byte.min(text.len());
    if !text.is_char_boundary(caret) {
        caret = text[..caret]
            .char_indices()
            .last()
            .map_or(0, |(index, _)| index);
    }
    let class = |character: char| {
        if character.is_alphanumeric() || character == '_' {
            0
        } else if character.is_whitespace() {
            1
        } else {
            2
        }
    };
    let character = text[caret..]
        .chars()
        .next()
        .or_else(|| text[..caret].chars().next_back());
    let Some(character) = character else {
        return (0, 0);
    };
    let wanted = class(character);
    let mut start = if caret == text.len() { caret } else { caret };
    while start > 0 {
        let previous = text[..start]
            .chars()
            .next_back()
            .map(|character| (class(character), character.len_utf8()));
        let Some((previous_class, length)) = previous else {
            break;
        };
        if previous_class != wanted {
            break;
        }
        start -= length;
    }
    let mut end = caret;
    if caret == text.len() {
        return (start, end);
    }
    while let Some(character) = text[end..].chars().next() {
        if class(character) != wanted {
            break;
        }
        end += character.len_utf8();
    }
    (start, end)
}

/// COM `GUID` layout.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const IID_IUNKNOWN: Guid = Guid {
    data1: 0,
    data2: 0,
    data3: 0,
    data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46],
};
const IID_IACC_PROP_SERVER: Guid = Guid {
    data1: 0x76c0_dbbb,
    data2: 0x15e0,
    data3: 0x4e7b,
    data4: [0xb6, 0x1b, 0x20, 0xee, 0xea, 0x20, 0x01, 0xe0],
};
const IID_IACC_PROP_SERVICES: Guid = Guid {
    data1: 0x6e26_e776,
    data2: 0x04f0,
    data3: 0x495d,
    data4: [0x80, 0xe4, 0x33, 0x30, 0x35, 0x2e, 0x31, 0x69],
};
const CLSID_ACC_PROP_SERVICES: Guid = Guid {
    data1: 0xb5f8_350b,
    data2: 0x0548,
    data3: 0x48b1,
    data4: [0xa6, 0xee, 0x88, 0xbd, 0x00, 0xb4, 0xa5, 0xe7],
};
const PROPID_ACC_NAME: Guid = Guid {
    data1: 0x608d_3df8,
    data2: 0x8128,
    data3: 0x4aa7,
    data4: [0xa4, 0x28, 0xf5, 0x5e, 0x49, 0x26, 0x72, 0x91],
};
const OBJID_CLIENT: u32 = 0xffff_fffc;
const CHILDID_SELF: u32 = 0;

/// `IAccPropServices` vtable; only the slots used here are typed.
#[repr(C)]
struct AccPropServicesVtbl {
    _unknown_and_unused: [usize; 8],
    set_hwnd_prop_server: unsafe extern "system" fn(
        *mut c_void,
        Handle,
        u32,
        u32,
        *const Guid,
        i32,
        *mut c_void,
        i32,
    ) -> i32,
    clear_hwnd_props:
        unsafe extern "system" fn(*mut c_void, Handle, u32, u32, *const Guid, i32) -> i32,
    _compose_hwnd_identity_string: usize,
    decompose_hwnd_identity_string: unsafe extern "system" fn(
        *mut c_void,
        *const u8,
        u32,
        *mut Handle,
        *mut u32,
        *mut u32,
    ) -> i32,
}

#[repr(C)]
struct AccPropServerVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_prop_value:
        unsafe extern "system" fn(*mut c_void, *const u8, u32, Guid, *mut Variant, *mut i32) -> i32,
}

/// A process-lifetime `IAccPropServer`, so reference counting is unnecessary.
#[repr(C)]
struct AccPropServer {
    vtbl: &'static AccPropServerVtbl,
}

/// Leading `VARIANT` fields; callers own the full structure.
#[repr(C)]
struct Variant {
    vt: u16,
    _reserved: [u16; 3],
    value: *mut c_void,
}

static DIFF_NAME_SERVER: AccPropServer = AccPropServer {
    vtbl: &AccPropServerVtbl {
        query_interface: acc_prop_server_query_interface,
        add_ref: acc_prop_server_add_ref,
        release: acc_prop_server_add_ref,
        get_prop_value: diff_get_prop_value,
    },
};

thread_local! {
    static ACC_PROP_SERVICES: std::cell::Cell<*mut c_void> = const { std::cell::Cell::new(null_mut()) };
}

/// The UI thread's `IAccPropServices`, created on first use and kept for the process.
unsafe fn acc_prop_services() -> Option<(*mut c_void, &'static AccPropServicesVtbl)> {
    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    let services = ACC_PROP_SERVICES.with(|cell| {
        if cell.get().is_null() {
            unsafe { CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED) };
            let mut services = null_mut();
            if unsafe {
                CoCreateInstance(
                    &CLSID_ACC_PROP_SERVICES,
                    null_mut(),
                    CLSCTX_INPROC_SERVER,
                    &IID_IACC_PROP_SERVICES,
                    &mut services,
                )
            } >= 0
            {
                cell.set(services);
            }
        }
        cell.get()
    });
    (!services.is_null()).then(|| {
        (services, unsafe {
            &**services.cast::<*const AccPropServicesVtbl>()
        })
    })
}

/// Names the diff controls and every virtual diff row for UI Automation and MSAA
/// through Dynamic Annotation. Rows are described on demand, so large diffs keep no
/// per-row accessibility strings. Without it, screen readers announce the neighbouring
/// "Recent Commits" label and nameless virtual rows.
unsafe fn register_diff_accessibility(diff_view: Handle, virtual_diff: Handle) {
    const ANNO_THIS: i32 = 0;
    const ANNO_CONTAINER: i32 = 1;
    let Some((services, vtbl)) = (unsafe { acc_prop_services() }) else {
        return;
    };
    let server = (&raw const DIFF_NAME_SERVER).cast_mut().cast();
    for (control, scope) in [(diff_view, ANNO_THIS), (virtual_diff, ANNO_CONTAINER)] {
        unsafe {
            (vtbl.set_hwnd_prop_server)(
                services,
                control,
                OBJID_CLIENT,
                CHILDID_SELF,
                &PROPID_ACC_NAME,
                1,
                server,
                scope,
            )
        };
    }
}

unsafe fn clear_diff_accessibility(control: Handle) {
    if let Some((services, vtbl)) = unsafe { acc_prop_services() } {
        unsafe {
            (vtbl.clear_hwnd_props)(
                services,
                control,
                OBJID_CLIENT,
                CHILDID_SELF,
                &PROPID_ACC_NAME,
                1,
            )
        };
    }
}

unsafe extern "system" fn acc_prop_server_query_interface(
    this: *mut c_void,
    iid: *const Guid,
    object: *mut *mut c_void,
) -> i32 {
    const E_NOINTERFACE: i32 = 0x8000_4002_u32 as i32;
    const E_POINTER: i32 = 0x8000_4003_u32 as i32;
    if object.is_null() || iid.is_null() {
        return E_POINTER;
    }
    let iid = unsafe { *iid };
    let supported = iid == IID_IUNKNOWN || iid == IID_IACC_PROP_SERVER;
    unsafe { *object = if supported { this } else { null_mut() } };
    if supported { 0 } else { E_NOINTERFACE }
}

unsafe extern "system" fn acc_prop_server_add_ref(_this: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn diff_get_prop_value(
    _this: *mut c_void,
    identity: *const u8,
    identity_length: u32,
    property: Guid,
    value: *mut Variant,
    has_property: *mut i32,
) -> i32 {
    const E_POINTER: i32 = 0x8000_4003_u32 as i32;
    const E_OUTOFMEMORY: i32 = 0x8007_000e_u32 as i32;
    const VT_BSTR: u16 = 8;
    if value.is_null() || has_property.is_null() {
        return E_POINTER;
    }
    unsafe { *has_property = 0 };
    if property != PROPID_ACC_NAME {
        return 0;
    }
    let Some((services, vtbl)) = (unsafe { acc_prop_services() }) else {
        return 0;
    };
    let (mut control, mut object, mut child) = (null_mut(), 0, 0);
    if unsafe {
        (vtbl.decompose_hwnd_identity_string)(
            services,
            identity,
            identity_length,
            &mut control,
            &mut object,
            &mut child,
        )
    } < 0
        || object != OBJID_CLIENT
    {
        return 0;
    }
    let Some(name) = (unsafe { diff_accessible_name(control, child) }) else {
        return 0;
    };
    let name = name.encode_utf16().collect::<Vec<_>>();
    let text = unsafe { SysAllocStringLen(name.as_ptr(), name.len() as u32) };
    if text.is_null() {
        return E_OUTOFMEMORY;
    }
    unsafe {
        (*value).vt = VT_BSTR;
        (*value).value = text.cast();
        *has_property = 1;
    }
    0
}

/// The accessible name of a diff control (`child == 0`) or one of its virtual rows.
/// Returns `None` while the app is busy so the default name is used instead.
unsafe fn diff_accessible_name(control: Handle, child: u32) -> Option<String> {
    if child == CHILDID_SELF {
        return Some("Diff".to_owned());
    }
    let app = unsafe { GetWindowLongPtrW(GetParent(control), GWLP_USERDATA) } as *mut RefCell<App>;
    if app.is_null() {
        return None;
    }
    let state = unsafe { &*app }.try_borrow().ok()?;
    let index = usize::try_from(child).ok()?.checked_sub(1)?;
    if !state.virtual_diff_active || state.virtual_diff != control {
        return None;
    }
    let line = state.virtual_diff_lines.get(index)?;
    let row_selected = unsafe { SendMessageW(control, LB_GETSEL, index, 0) } > 0;
    let text_selected = state
        .virtual_diff_text_selection
        .is_some_and(|selection| virtual_text_selection_contains_row(selection, index));
    Some(virtual_diff_accessible_text_with_selection(
        line,
        row_selected,
        text_selected,
    ))
}

/// The name of virtual diff row `child`; MSAA numbers list items from 1.
#[cfg(test)]
fn virtual_diff_row_name(lines: &[VirtualDiffLine], active: bool, child: u32) -> Option<String> {
    let index = usize::try_from(child).ok()?.checked_sub(1)?;
    active
        .then(|| lines.get(index))
        .flatten()
        .map(virtual_diff_accessible_text)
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
    if app.is_null() {
        return unsafe { DefSubclassProc(window, message, wparam, lparam) };
    }
    let Ok(state) = (unsafe { &*app }).try_borrow() else {
        if message == WM_PAINT {
            unsafe { request_deferred_repaint(parent) };
        }
        return unsafe { DefSubclassProc(window, message, wparam, lparam) };
    };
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
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

unsafe fn repository_tab_hit_index(window: Handle, lparam: isize) -> Option<usize> {
    let (x, y) = mouse_position(lparam);
    unsafe { repository_tab_index_at(window, x, y) }
}

unsafe fn repository_tab_index_at(window: Handle, x: i32, y: i32) -> Option<usize> {
    const TCM_GETITEMCOUNT: u32 = 0x1304;
    const TCM_GETITEMRECT: u32 = 0x130a;
    let count = unsafe { SendMessageW(window, TCM_GETITEMCOUNT, 0, 0) }.max(0) as usize;
    for index in 0..count {
        let mut rect = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe {
            SendMessageW(
                window,
                TCM_GETITEMRECT,
                index,
                &mut rect as *mut Rect as isize,
            )
        } != 0
            && x >= rect.left
            && x <= rect.right
            && y >= rect.top
            && y <= rect.bottom
        {
            return Some(index);
        }
    }
    None
}

unsafe extern "system" fn repository_tab_subclass_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
    _subclass_id: usize,
    _reference_data: usize,
) -> isize {
    let parent = unsafe { GetParent(window) };
    let app = unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) } as *mut RefCell<App>;
    if app.is_null() {
        return unsafe { DefSubclassProc(window, message, wparam, lparam) };
    }
    if message == WM_MBUTTONUP {
        const TCM_GETCURSEL: u32 = 0x130b;
        let display_index = unsafe { SendMessageW(window, TCM_GETCURSEL, 0, 0) }.max(0) as usize;
        unsafe { PostMessageW(parent, WM_APP_CLOSE_TAB, display_index, 0) };
        return 0;
    }
    if message == WM_LBUTTONDOWN {
        if let Some(display_index) = unsafe { repository_tab_hit_index(window, lparam) }
            && let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
            && let Some(repository_index) = repository_display_indices(&state)
                .get(display_index)
                .copied()
        {
            state.repository_tab_drag = Some(repository_index);
            unsafe { SetCapture(window) };
            return 0;
        }
    }
    if message == WM_LBUTTONUP {
        let target = unsafe { repository_tab_hit_index(window, lparam) };
        if let Ok(mut state) = (unsafe { &*app }).try_borrow_mut()
            && let Some(source) = state.repository_tab_drag.take()
        {
            unsafe { ReleaseCapture() };
            if let Some(target) = target {
                unsafe { PostMessageW(parent, WM_APP_MOVE_TAB, source, target as isize) };
            }
            return 0;
        }
    }
    let result = unsafe { DefSubclassProc(window, message, wparam, lparam) };
    if message == WM_PAINT {
        unsafe { paint_repository_tab_strip(window) };
        return result;
    }
    result
}

unsafe fn paint_repository_tab_strip(window: Handle) {
    const TCM_GETITEMCOUNT: u32 = 0x1304;
    const TCM_GETITEMRECT: u32 = 0x130a;
    let dc = unsafe { GetDC(window) };
    if dc.is_null() {
        return;
    }
    let mut client = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    unsafe { GetClientRect(window, &mut client) };
    let background = unsafe { GetSysColorBrush(15) };
    unsafe { FillRect(dc, &client, background) };
    let count = unsafe { SendMessageW(window, TCM_GETITEMCOUNT, 0, 0) }.max(0) as usize;
    for item_id in 0..count {
        let mut item_rect = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe {
            SendMessageW(
                window,
                TCM_GETITEMRECT,
                item_id,
                &mut item_rect as *mut Rect as isize,
            )
        } == 0
        {
            continue;
        }
        let draw = DrawItemStruct {
            control_type: 1,
            control_id: u32::from(ID_REPOSITORY_TABS),
            item_id: item_id as u32,
            item_action: 1,
            item_state: 0,
            item_window: window,
            dc,
            item_rect,
            item_data: 0,
        };
        unsafe { draw_repository_tab(&draw) };
    }
    unsafe { ReleaseDC(window, dc) };
}

unsafe fn rebuild_repository_tabs(app: &App) {
    const TCM_FIRST: u32 = 0x1300;
    const TCM_DELETEALLITEMS: u32 = TCM_FIRST + 9;
    const TCM_INSERTITEMW: u32 = TCM_FIRST + 62;
    const TCM_SETCURSEL: u32 = TCM_FIRST + 12;
    const TCIF_TEXT: u32 = 0x0001;
    unsafe {
        SendMessageW(app.repository_tabs, TCM_DELETEALLITEMS, 0, 0);
        let displayed = repository_display_indices(app);
        let labels: Vec<(usize, String)> = displayed
            .iter()
            .copied()
            .map(|repository_index| {
                let state = &app.repos[repository_index];
                let name = state
                    .repository
                    .root()
                    .file_name()
                    .unwrap_or(state.repository.root().as_os_str())
                    .to_string_lossy()
                    .into_owned();
                let story = effective_story_id(state);
                let hidden_count = story.as_ref().map_or(0, |story| {
                    app.repos
                        .iter()
                        .filter(|repo| effective_story_id(repo).as_deref() == Some(story))
                        .count()
                        .saturating_sub(1)
                });
                let label = if app.group_by_story {
                    if story
                        .as_ref()
                        .is_some_and(|story| app.collapsed_stories.contains(story))
                    {
                        format!("Story {} (+{hidden_count})", story.unwrap())
                    } else {
                        repository_story_tab_label(&name, &state.current_head, story.as_deref())
                    }
                } else {
                    if app.group_by_repository {
                        let common = state.repository.common_dir();
                        let hidden_count = app
                            .repos
                            .iter()
                            .filter(|repo| repo.repository.common_dir() == common)
                            .count()
                            .saturating_sub(1);
                        if app.collapsed_repositories.contains(common) {
                            format!(
                                "{} (+{hidden_count})",
                                common
                                    .file_name()
                                    .unwrap_or(common.as_os_str())
                                    .to_string_lossy()
                            )
                        } else {
                            repository_tab_label(&name, &state.current_head)
                        }
                    } else {
                        repository_tab_label(&name, &state.current_head)
                    }
                };
                (repository_index, label)
            })
            .collect();
        TAB_PAINT.with(|paint| {
            *paint.borrow_mut() = labels
                .iter()
                .map(|(repository_index, label)| RepositoryTabPaint {
                    text: label.clone(),
                    group_color: repository_tab_group_color(app, *repository_index),
                    group_marker: repository_tab_group_marker(app, *repository_index),
                })
                .collect();
        });
        let dc = GetDC(app.repository_tabs);
        let font = app.fonts.as_ref().map_or(null_mut(), |fonts| fonts.ui);
        let previous = if dc.is_null() || font.is_null() {
            null_mut()
        } else {
            SelectObject(dc, font)
        };
        let mut line_height = 22;
        let mut max_text_width = 0;
        if !dc.is_null() {
            let mut size = Point { x: 0, y: 0 };
            let sample = wide("Ag");
            GetTextExtentPoint32W(dc, sample.as_ptr(), 2, &mut size);
            line_height = size.y.max(8);
            for (_, label) in &labels {
                let text = wide(label);
                GetTextExtentPoint32W(
                    dc,
                    text.as_ptr(),
                    text.len().saturating_sub(1) as i32,
                    &mut size,
                );
                max_text_width = max_text_width.max(size.x);
            }
            if !previous.is_null() {
                SelectObject(dc, previous);
            }
            ReleaseDC(app.repository_tabs, dc);
        }
        if let Some(fonts) = app.fonts.as_ref() {
            line_height = fonts.ui_line;
        }
        let (tab_width, tab_height) = repository_tab_item_size(max_text_width, line_height);
        SendMessageW(
            app.repository_tabs,
            0x1329,
            0,
            (tab_height << 16 | tab_width) as isize,
        );
        // Variable-width tabs size to their text plus this padding per side; reserve the
        // insets `draw_repository_tab` uses, including the group badge when shown.
        let badges = displayed
            .iter()
            .any(|repository| repository_tab_group_color(app, *repository).is_some());
        let horizontal_padding = if badges { 26 } else { 12 };
        const TCM_SETPADDING: u32 = 0x132b;
        SendMessageW(
            app.repository_tabs,
            TCM_SETPADDING,
            0,
            (3 << 16 | horizontal_padding) as isize,
        );
        for (display_index, (repository_index, label)) in labels.into_iter().enumerate() {
            let mut text = wide(&label);
            let item = TabControlItemW {
                mask: TCIF_TEXT,
                state: 0,
                state_mask: 0,
                text: text.as_mut_ptr(),
                text_max: text.len() as i32,
                image: -1,
                lparam: repository_index as isize,
            };
            SendMessageW(
                app.repository_tabs,
                TCM_INSERTITEMW,
                display_index,
                &item as *const TabControlItemW as isize,
            );
        }
        let selected = displayed
            .iter()
            .position(|index| *index == app.active_repo)
            .unwrap_or(0);
        SendMessageW(app.repository_tabs, TCM_SETCURSEL, selected, 0);
        ShowWindow(app.repository_tabs, SW_SHOW);
        InvalidateRect(app.repository_tabs, null(), 0);
        let repository_path = GetDlgItem(
            GetParent(app.repository_tabs),
            i32::from(ID_REPOSITORY_PATH),
        );
        if !repository_path.is_null() {
            let label = wide(&repository_path_text(app.repository.root()));
            SendMessageW(repository_path, WM_SETTEXT, 0, label.as_ptr() as isize);
        }
    }
}

fn repository_tab_item_size(text_width: i32, line_height: i32) -> (i32, i32) {
    let horizontal_padding = line_height.saturating_mul(28) / 15;
    (
        (text_width + horizontal_padding).max(96),
        (line_height + 10).clamp(28, 44),
    )
}

fn repository_display_indices(app: &App) -> Vec<usize> {
    repository_display_indices_from(
        &app.repos,
        app.active_repo,
        app.group_by_story,
        &app.collapsed_stories,
        app.group_by_repository,
        &app.collapsed_repositories,
    )
}

fn repository_display_indices_from(
    repos: &[Win32RepoState],
    active: usize,
    group_by_story: bool,
    collapsed_stories: &std::collections::HashSet<String>,
    group_by_repository: bool,
    collapsed_repositories: &std::collections::HashSet<PathBuf>,
) -> Vec<usize> {
    if group_by_repository {
        let mut seen = std::collections::HashSet::new();
        let active_common = repos
            .get(active)
            .map(|repo| repo.repository.common_dir().to_path_buf());
        return repos
            .iter()
            .enumerate()
            .filter_map(|(index, repo)| {
                let common = repo.repository.common_dir().to_path_buf();
                if !collapsed_repositories.contains(&common) {
                    return Some(index);
                }
                if active_common.as_ref() == Some(&common) && index != active {
                    return None;
                }
                seen.insert(common).then_some(index)
            })
            .collect();
    }
    if !group_by_story {
        return (0..repos.len()).collect();
    }
    let mut seen = std::collections::HashSet::new();
    let active_story = repos.get(active).and_then(effective_story_id);
    repos
        .iter()
        .enumerate()
        .filter_map(|(index, repo)| match effective_story_id(repo) {
            Some(story) if collapsed_stories.contains(&story) => {
                if active_story.as_deref() == Some(&story) && index != active {
                    return None;
                }
                seen.insert(story).then_some(index)
            }
            _ => Some(index),
        })
        .collect()
}

fn effective_story_id(repo: &Win32RepoState) -> Option<String> {
    repo.story_override
        .clone()
        .or_else(|| story_id_from_branch(&repo.current_head))
}

fn repository_story_tab_label(repository: &str, branch: &str, story: Option<&str>) -> String {
    let repository_label = repository_tab_label(repository, branch);
    story.map_or(repository_label.clone(), |story| {
        format!("Story {story} | {repository_label}")
    })
}

fn repository_tab_group_color(app: &App, repository_index: usize) -> Option<u32> {
    let repo = app.repos.get(repository_index)?;
    let key = if app.group_by_story {
        PathBuf::from(effective_story_id(repo)?)
    } else if app.group_by_repository {
        repo.repository.common_dir().to_path_buf()
    } else {
        return None;
    };
    let colors = [
        0x00_9a_79_4e,
        0x00_4f_a1_59,
        0x00_59_57_e1,
        0x00_a1_7a_b0,
        0x00_2b_8e_f2,
    ];
    let hash = key.to_string_lossy().bytes().fold(0usize, |hash, byte| {
        hash.wrapping_mul(33) + usize::from(byte)
    });
    Some(colors[hash % colors.len()])
}

fn repository_tab_group_marker(app: &App, repository_index: usize) -> Option<bool> {
    let repo = app.repos.get(repository_index)?;
    if app.group_by_story {
        let story = effective_story_id(repo)?;
        let count = app
            .repos
            .iter()
            .filter(|candidate| effective_story_id(candidate).as_deref() == Some(&story))
            .count();
        return (count > 1).then(|| app.collapsed_stories.contains(&story));
    }
    if app.group_by_repository {
        let common = repo.repository.common_dir();
        let count = app
            .repos
            .iter()
            .filter(|candidate| candidate.repository.common_dir() == common)
            .count();
        return (count > 1).then(|| app.collapsed_repositories.contains(common));
    }
    None
}

/// Paints one tab from the cached `TAB_PAINT` data, never from `App`, so it also works
/// while a tab switch holds the app borrowed. The selection comes from the control itself.
unsafe fn draw_repository_tab(draw: &DrawItemStruct) {
    const TCM_GETCURSEL: u32 = 0x130b;
    let Some((text, group_color, group_marker)) = TAB_PAINT.with(|paint| {
        paint
            .borrow()
            .get(draw.item_id as usize)
            .map(|item| (item.text.clone(), item.group_color, item.group_marker))
    }) else {
        return;
    };
    let selected =
        unsafe { SendMessageW(draw.item_window, TCM_GETCURSEL, 0, 0) } == draw.item_id as isize;
    let (background_color, border_color) = repository_tab_colors(selected);
    let strip = unsafe { GetSysColorBrush(15) };
    unsafe { FillRect(draw.dc, &draw.item_rect, strip) };
    let face = repository_tab_face(draw.item_rect, selected);
    let border = unsafe { CreateSolidBrush(border_color) };
    let background = unsafe { CreateSolidBrush(background_color) };
    let outer = repository_tab_polygon(face);
    let inner_bottom = if selected {
        face.bottom
    } else {
        face.bottom - 1
    };
    let inner = repository_tab_polygon(Rect {
        left: face.left + 1,
        top: face.top + 1,
        right: face.right - 1,
        bottom: inner_bottom,
    });
    // Polygon otherwise adds the DC's default black outline to both fills.
    let pen = unsafe { CreatePen(5, 0, 0) };
    let previous_pen = unsafe { SelectObject(draw.dc, pen) };
    let previous_brush = unsafe { SelectObject(draw.dc, border) };
    unsafe { Polygon(draw.dc, outer.as_ptr(), outer.len() as i32) };
    unsafe { SelectObject(draw.dc, background) };
    unsafe { Polygon(draw.dc, inner.as_ptr(), inner.len() as i32) };
    unsafe {
        SelectObject(draw.dc, previous_brush);
        SelectObject(draw.dc, previous_pen);
        DeleteObject(pen);
        DeleteObject(border);
        DeleteObject(background);
    }
    let text = wide(&text);
    let icon_size = 20;
    let icon_left = face.left + 8;
    let icon_top = face.top + (face.bottom - face.top - icon_size) / 2;
    if let Some(color) = group_color {
        let icon = Rect {
            left: icon_left,
            top: icon_top,
            right: icon_left + icon_size,
            bottom: icon_top + icon_size,
        };
        let brush = unsafe { CreateSolidBrush(color) };
        unsafe {
            FillRect(draw.dc, &icon, brush);
            DeleteObject(brush);
        }
        if let Some(collapsed) = group_marker {
            let white = unsafe { CreateSolidBrush(0x00ff_ffff) };
            let horizontal = Rect {
                left: icon.left + 5,
                top: icon.top + 9,
                right: icon.right - 5,
                bottom: icon.top + 11,
            };
            unsafe { FillRect(draw.dc, &horizontal, white) };
            if collapsed {
                let vertical = Rect {
                    left: icon.left + 9,
                    top: icon.top + 5,
                    right: icon.left + 11,
                    bottom: icon.bottom - 5,
                };
                unsafe { FillRect(draw.dc, &vertical, white) };
            }
            unsafe { DeleteObject(white) };
        }
    }
    let text_left = if group_color.is_some() {
        icon_left + icon_size + 7
    } else {
        face.left + 8
    };
    let font = unsafe { SendMessageW(draw.item_window, WM_GETFONT, 0, 0) } as Handle;
    let previous_font = if font.is_null() {
        null_mut()
    } else {
        unsafe { SelectObject(draw.dc, font) }
    };
    unsafe {
        SetBkMode(draw.dc, 1);
        SetTextColor(draw.dc, if selected { 0x0000_0000 } else { 0x0040_4040 });
        let mut text_rect = Rect {
            left: text_left,
            top: face.top + 2,
            right: face.right - 9,
            bottom: face.bottom - 2,
        };
        DrawTextW(
            draw.dc,
            text.as_ptr(),
            text.len().saturating_sub(1) as i32,
            &mut text_rect,
            0x0004 | 0x0020 | 0x0800 | 0x8000,
        );
        if !previous_font.is_null() {
            SelectObject(draw.dc, previous_font);
        }
    }
}
fn repository_tab_colors(selected: bool) -> (u32, u32) {
    if selected {
        (0x00ff_ffff, 0x00a6_a6a6)
    } else {
        (0x00d9_d9d9, 0x00bf_bfbf)
    }
}

fn repository_tab_face(item: Rect, selected: bool) -> Rect {
    Rect {
        left: item.left + 2,
        top: item.top + 2,
        right: (item.right - 2).max(item.left + 3),
        bottom: if selected {
            item.bottom
        } else {
            (item.bottom - 2).max(item.top + 3)
        },
    }
}

fn repository_tab_polygon(face: Rect) -> [Point; 6] {
    [
        Point {
            x: face.left + 4,
            y: face.top,
        },
        Point {
            x: face.right - 4,
            y: face.top,
        },
        Point {
            x: face.right,
            y: face.top + 4,
        },
        Point {
            x: face.right,
            y: face.bottom,
        },
        Point {
            x: face.left,
            y: face.bottom,
        },
        Point {
            x: face.left,
            y: face.top + 4,
        },
    ]
}

fn sort_repository_tabs(app: &mut App) {
    if (!app.group_by_story && !app.group_by_repository) || app.repos.len() < 2 {
        return;
    }
    let active_root = app.repository.root().to_path_buf();
    if app.group_by_repository {
        app.repos
            .sort_by_key(|repo| repo.repository.common_dir().to_string_lossy().into_owned());
    } else {
        app.repos.sort_by(|left, right| {
            let key = |repo: &Win32RepoState| match effective_story_id(repo) {
                Some(story) => (0, story.parse::<u64>().unwrap_or(u64::MAX), story),
                None => (1, u64::MAX, String::new()),
            };
            key(left).cmp(&key(right))
        });
    }
    if let Some(index) = App::repository_index(&app.repos, &active_root) {
        app.active_repo = index;
    }
}

fn restore_repository_tab_order(app: &mut App) {
    let active_root = app.repository.root().to_path_buf();
    let rank: HashMap<PathBuf, usize> = app
        .repository_order
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, path)| (path, index))
        .collect();
    app.repos.sort_by_key(|repo| {
        rank.get(repo.repository.root())
            .copied()
            .unwrap_or(usize::MAX)
    });
    if let Some(index) = App::repository_index(&app.repos, &active_root) {
        app.active_repo = index;
    }
}

fn repository_tab_label(repository: &str, _branch: &str) -> String {
    repository.to_owned()
}

fn repository_tab_tooltip(repo: &Win32RepoState) -> String {
    let path = repo.repository.root().display();
    let branch = (!repo.current_head.is_empty())
        .then(|| repo.current_head.as_str())
        .unwrap_or("(no branch)");
    let story = match (&repo.story_id, &repo.story_details) {
        (Some(id), Win32StoryDetailsState::Ready(details)) => {
            format!("\nStory {id}: {} [{}]", details.title, details.state)
        }
        (Some(id), Win32StoryDetailsState::Loading) => format!("\nStory {id}: loading..."),
        (Some(id), Win32StoryDetailsState::Error(error)) => {
            format!("\nStory {id}: {error}")
        }
        (Some(id), Win32StoryDetailsState::Idle) => format!("\nStory {id}"),
        (None, _) => String::new(),
    };
    format!("{path}\n{branch}{story}")
}

fn story_details_message(details: &StoryDetails) -> String {
    format!(
        "{} | {}\nWork item {}\n\n{}",
        details.title, details.state, details.id, details.description
    )
}

unsafe fn update_story_controls(app: &App) {
    let visible = app.story_id.is_some();
    for id in [ID_STORY_TITLE, ID_STORY_DETAILS, ID_STORY_REFRESH] {
        unsafe { ShowWindow(control_by_id(app, id), if visible { SW_SHOW } else { 0 }) };
    }
    if visible {
        let summary = app.story_id.as_deref().map_or_else(String::new, |story| {
            let status = match &app.story_details {
                Win32StoryDetailsState::Ready(details) => details.title.clone(),
                Win32StoryDetailsState::Error(_) => "Unavailable (Details / Refresh)".to_owned(),
                Win32StoryDetailsState::Idle | Win32StoryDetailsState::Loading => {
                    "Loading...".to_owned()
                }
            };
            format!("Story: {story} - {status}")
        });
        set_text(unsafe { control_by_id(app, ID_STORY_TITLE) }, &summary);
        unsafe {
            EnableWindow(
                control_by_id(app, ID_STORY_REFRESH),
                i32::from(!matches!(
                    app.story_details,
                    Win32StoryDetailsState::Loading
                )),
            )
        };
    }
}

fn update_story_identity(repo: &mut Win32RepoState, organization: Result<Option<String>, String>) {
    let story_id = repo
        .story_override
        .clone()
        .or_else(|| story_id_from_branch(&repo.current_head));
    let (organization, organization_error) = match organization {
        Ok(organization) => (organization, None),
        Err(error) => (None, Some(error)),
    };
    let changed = story_id != repo.story_id || organization != repo.ado_organization;
    repo.story_id = story_id;
    repo.ado_organization = organization;
    if let Some(error) = organization_error {
        repo.story_details = Win32StoryDetailsState::Error(error);
    } else if changed || matches!(repo.story_details, Win32StoryDetailsState::Idle) {
        repo.story_details = Win32StoryDetailsState::Idle;
    }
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
            if tcl_framed_control(id) {
                WS_EX_CLIENTEDGE
            } else {
                0
            },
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
    commit_line: i32,
    row: i32,
    label: i32,
    gap: i32,
}

impl LayoutMetrics {
    fn from_line_height(line: i32) -> Self {
        let line = line.max(8);
        Self {
            line,
            commit_line: line,
            row: line + 12,
            label: line + 2,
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
    file_content_bottom: i32,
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
    let tab_top = 2;
    let tab_left = 4;
    let tab_height = m.line + 10;
    let mut top = tab_top
        + if shown(ID_REPOSITORY_TABS) {
            tab_height + 1
        } else {
            0
        };
    rects.push((
        ID_REPOSITORY_TABS,
        LayoutRect {
            x: tab_left,
            y: tab_top,
            width: right - left,
            height: tab_height,
        },
    ));
    let tab_button_gap = m.gap / 2;
    let tab_buttons = [
        (ID_TAB_CONTROLS, compact(ID_TAB_CONTROLS).width),
        (ID_EXPAND_ALL_STORIES, m.scale(20)),
        (ID_COLLAPSE_ALL_STORIES, m.scale(20)),
        (ID_RESCAN_ALL, compact(ID_RESCAN_ALL).width),
    ];
    let tab_buttons_width = tab_buttons.iter().map(|(_, width)| *width).sum::<i32>()
        + tab_button_gap * (tab_buttons.len() as i32 - 1);
    let tab_x = (right - tab_buttons_width).max(tab_left);
    let tabs = rects
        .iter_mut()
        .find(|(id, _)| *id == ID_REPOSITORY_TABS)
        .expect("repository tabs layout");
    tabs.1.width = (tab_x - tab_left - tab_button_gap).max(1);
    let mut tab_control_x = tab_x;
    for (id, tab_button_width) in tab_buttons {
        rects.push((
            id,
            LayoutRect {
                x: tab_control_x,
                y: tab_top + 2,
                width: tab_button_width,
                height: (tab_height - 4).max(20),
            },
        ));
        tab_control_x += tab_button_width + tab_button_gap;
    }
    let metadata_width = right - left;
    let metadata_column = metadata_width / 4;
    let branch_label_width = label(ID_BRANCH_LABEL).width;
    let story_visible = shown(ID_STORY_TITLE);
    let details_width = button(ID_STORY_DETAILS).width;
    let refresh_width = button(ID_STORY_REFRESH).width;
    let story_left = left + metadata_width / 2 + m.gap;
    let inline_story = story_visible
        && right - story_left - details_width - refresh_width - m.gap * 2 >= m.scale(160);
    rects.push((
        ID_REPOSITORY_PATH,
        LayoutRect {
            x: left,
            y: top,
            width: metadata_column.max(1),
            height: m.label,
        },
    ));
    rects.push((
        ID_BRANCH_LABEL,
        LayoutRect {
            x: left + metadata_column + m.gap,
            y: top,
            width: branch_label_width.min((metadata_column - m.gap).max(1)),
            height: m.label,
        },
    ));
    rects.push((
        ID_BRANCH_VALUE,
        LayoutRect {
            x: left
                + metadata_column
                + m.gap
                + branch_label_width.min((metadata_column - m.gap).max(1)),
            y: top,
            width: ((if inline_story {
                left + metadata_width / 2
            } else {
                right
            }) - (left
                + metadata_column
                + m.gap
                + branch_label_width.min((metadata_column - m.gap).max(1))))
            .min(metadata_column)
            .max(1),
            height: m.label,
        },
    ));
    let metadata_top = top;
    top += m.label + m.gap;
    if story_visible {
        let story_left = if inline_story { story_left } else { left };
        let title_width =
            (right - story_left - details_width - refresh_width - m.gap * 2).max(m.scale(80));
        for (id, x, width) in [
            (ID_STORY_TITLE, story_left, title_width),
            (
                ID_STORY_DETAILS,
                story_left + title_width + m.gap,
                details_width,
            ),
            (ID_STORY_REFRESH, right - refresh_width, refresh_width),
        ] {
            rects.push((
                id,
                LayoutRect {
                    x,
                    y: if inline_story { metadata_top } else { top },
                    width,
                    height: m.label,
                },
            ));
        }
        if !inline_story {
            top += m.label + m.gap;
        }
    }
    for row in toolbar.into_iter().map(visible) {
        if !row.is_empty() {
            top = flow_layout(&row, left, top, right, m.row, m.gap, &mut rects) + m.gap;
        }
    }
    let header_top = top;

    let min_column = 300.max(width / 5).min(width / 2).max(80);
    let max_column = (width * 2 / 5).min(width - m.scale(420)).max(min_column);
    let file_column = panes
        .map(|panes| panes.file_column)
        .unwrap_or(width / 4)
        .clamp(min_column, max_column);
    // The two panes meet the 5px sash edge-to-edge, like Tcl's Panedwindow.
    let column_right = file_column - 2;
    let pane_left = file_column + 3;

    let status_y = (height - 8 - m.label).max(header_top);
    let bottom_buttons = visible(PRIMARY_ACTIONS.into_iter().map(compact).collect());
    let buttons_width = bottom_buttons
        .iter()
        .map(|item| item.width)
        .max()
        .unwrap_or(m.scale(96))
        .max(96);
    let action_left = pane_left;
    let buttons_right = action_left + buttons_width;
    let compact_gap = 0;
    let commit_left = buttons_right + compact_gap;
    let compact_row = m.row;
    let button_stack_height = bottom_buttons.len() as i32 * compact_row
        + (bottom_buttons.len() as i32 - 1).max(0) * compact_gap;
    let band_height = button_stack_height.max(m.commit_line * 9);
    let band_top = (status_y - m.gap - band_height).max(header_top + m.label);
    for (index, item) in bottom_buttons.into_iter().enumerate() {
        rects.push((
            item.id,
            LayoutRect {
                x: action_left,
                y: band_top + index as i32 * (compact_row + compact_gap),
                width: buttons_width,
                height: compact_row,
            },
        ));
    }
    let amend_width = text_width(ID_AMEND_CHECK) + m.line + m.gap;
    let commit_editor = LayoutRect {
        x: commit_left,
        y: band_top,
        width: right - commit_left,
        height: band_height,
    };
    let (commit_label, amend_check) =
        commit_header_rects(commit_editor, m.label, amend_width, m.gap);
    rects.push((ID_COMMIT_LABEL, commit_label));
    rects.push((ID_COMMIT_MESSAGE, commit_editor));
    rects.push((ID_AMEND_CHECK, amend_check));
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
    let file_content_bottom = (status_y - m.gap).max(header_top + m.label);

    let list_width = (column_right - left).max(m.scale(40));
    let list_top = header_top + m.label + 2;
    let lists_space = file_content_bottom - list_top - (m.gap + m.label + 2);
    let list_row = file_list_row_height(m.line);
    let min_list = (list_row * 3).min(lists_space / 2).max(1);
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
            (file_content_bottom - staged_top).max(1),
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
    let history_top = header_bottom
        + if !header.is_empty() || shown(ID_HISTORY_LIST) {
            2
        } else {
            0
        };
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
    let button_region_width = m.scale(434);
    let file_width = m.scale(44);
    let minimum_path_width = m.scale(80);
    let status_width =
        (pane_width - button_region_width - file_width - minimum_path_width).clamp(1, m.scale(190));
    let path_width = (pane_width - status_width - file_width - button_region_width).max(1);
    for (id, x, width) in [
        (ID_DIFF_HEADER_STATUS, pane_left, status_width),
        (ID_DIFF_HEADER_FILE, pane_left + status_width, file_width),
        (
            ID_DIFF_HEADER_PATH,
            pane_left + status_width + file_width,
            path_width,
        ),
        (ID_DIFF_SIDE_BY_SIDE, right - m.scale(326), m.scale(100)),
        (ID_DIFF_RENDERER, right - m.scale(434), m.scale(100)),
        (ID_DIFF_PREVIOUS, right - m.scale(218), m.scale(100)),
        (ID_DIFF_NEXT, right - m.scale(110), m.scale(100)),
    ] {
        let (y, height) = if matches!(
            id,
            ID_DIFF_PREVIOUS | ID_DIFF_NEXT | ID_DIFF_SIDE_BY_SIDE | ID_DIFF_RENDERER
        ) {
            (diff_header_top + 2, (m.label - 4).max(1))
        } else {
            (diff_header_top, m.label)
        };
        rects.push((
            id,
            LayoutRect {
                x,
                y,
                width,
                height,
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
    let diff_frame_left = pane_left + 2;
    let diff_frame_width = pane_width - 4;
    rects.push((
        ID_DIFF_GUTTER,
        LayoutRect {
            x: diff_frame_left,
            y: diff_top + 2,
            width: gutter_width,
            height: (content_bottom - diff_top - 4).max(1),
        },
    ));
    rects.push((
        ID_DIFF_MAP,
        LayoutRect {
            x: diff_frame_left + diff_frame_width - map_width,
            y: diff_top + 2,
            width: map_width,
            height: (content_bottom - diff_top - 4).max(1),
        },
    ));
    rects.push((
        ID_DIFF,
        LayoutRect {
            x: diff_frame_left + gutter_width,
            y: diff_top + 2,
            width: diff_frame_width - gutter_width - map_width,
            height: (content_bottom - diff_top - 4).max(1),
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
            file_content_bottom,
            gap: m.gap,
            min_column,
            max_column,
            min_list,
            max_staged,
        },
    }
}

fn pane_drag_at(x: i32, y: i32, panes: GuiPaneGeometry, bounds: PaneBounds) -> Option<PaneDrag> {
    let vertical = (panes.file_column - x).abs() <= 4
        && y >= bounds.header_top
        && y <= bounds.file_content_bottom;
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
    let mut metrics = LayoutMetrics::from_line_height(
        app.fonts
            .as_ref()
            .map_or_else(|| measure("Ag").y, |fonts| fonts.ui_line),
    );
    if let Some(fonts) = app.fonts.as_ref() {
        metrics.commit_line = fonts.diff_line;
    }
    let text_width = |id: u16| {
        let text = match id {
            // Reserve room for the longest refresh text so the header does not reflow.
            ID_HISTORY_LABEL => "Recent Commits (unavailable)".to_owned(),
            ID_STAGE_HUNK => "Unstage Hunk From Commit".to_owned(),
            ID_STAGE_LINE => "Unstage Lines From Commit".to_owned(),
            _ => get_text(unsafe { control_by_id(app, id) }).replace('&', ""),
        };
        measure(&text).x
    };
    // The control's own WS_VISIBLE bit, so layout works before the main window is shown.
    let shown = |id: u16| {
        let control = unsafe { control_by_id(app, id) };
        !control.is_null() && unsafe { GetWindowLongPtrW(control, -16) } as u32 & WS_VISIBLE != 0
    };
    let mut panes = app.pane_geometry;
    if app.autosize_file_lists
        && !app.file_column_pinned
        && app.pane_drag != Some(PaneDrag::FileColumn)
    {
        let content_width = app
            .statuses
            .iter()
            .map(|status| measure(&status.path.to_string_lossy()).x + 40)
            .max()
            .unwrap_or(0);
        let staged_height = panes.map_or(0, |panes| panes.staged_height);
        panes = Some(GuiPaneGeometry {
            file_column: content_width,
            staged_height,
        });
    }
    let mut layout = main_layout(width, height, metrics, panes, &text_width, &shown);
    if app.autosize_file_lists
        && !app.file_list_split_pinned
        && app.pane_drag != Some(PaneDrag::StagedHeight)
    {
        let available = (layout.bounds.file_content_bottom
            - layout.bounds.list_top
            - layout.bounds.gap
            - metrics.label
            - 2)
        .max(1);
        let unstaged_count = app.unstaged_labels.len();
        let staged_count = app.staged_labels.len();
        let mut split = layout.panes;
        split.staged_height = file_list_split_height(
            available,
            unstaged_count,
            staged_count,
            file_list_row_height(metrics.line),
        );
        layout = main_layout(width, height, metrics, Some(split), &text_width, &shown);
    }
    for list in [app.staged_list, app.unstaged_list, app.history_list] {
        unsafe {
            SendMessageW(
                list,
                LB_SETITEMHEIGHT,
                0,
                file_list_row_height(metrics.line) as isize,
            )
        };
    }
    let commit_columns = app.commit_message_columns;
    let diff_font = app.fonts.as_ref().map_or(null_mut(), |fonts| fonts.diff);
    if !diff_font.is_null() {
        let ui_font = unsafe { SelectObject(dc, diff_font) };
        let character_width = measure("0").x.max(1);
        fit_diff_gutter(
            &mut layout.rects,
            character_width,
            app.diff_options.whole_file,
        );
        if let Some((_, rect)) = layout
            .rects
            .iter_mut()
            .find(|(id, _)| *id == ID_COMMIT_MESSAGE)
        {
            rect.width = commit_editor_width(commit_columns, character_width, rect.width);
        }
        let commit_editor = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_COMMIT_MESSAGE)
            .map(|(_, rect)| *rect);
        if let Some(editor) = commit_editor {
            let amend_width = text_width(ID_AMEND_CHECK) + metrics.line + metrics.gap;
            let (label, amend) =
                commit_header_rects(editor, metrics.label, amend_width, metrics.gap);
            if let Some((_, rect)) = layout
                .rects
                .iter_mut()
                .find(|(id, _)| *id == ID_COMMIT_LABEL)
            {
                *rect = label;
            }
            if let Some((_, rect)) = layout
                .rects
                .iter_mut()
                .find(|(id, _)| *id == ID_AMEND_CHECK)
            {
                *rect = amend;
            }
        }
        if !ui_font.is_null() {
            unsafe { SelectObject(dc, ui_font) };
        }
    }
    if !previous.is_null() {
        unsafe { SelectObject(dc, previous) };
    }
    unsafe { ReleaseDC(window, dc) };
    app.pane_geometry = Some(layout.panes);
    app.pane_bounds = Some(layout.bounds);
    for (id, mut rect) in layout.rects {
        if matches!(id, ID_STAGED_LIST | ID_UNSTAGED_LIST) {
            rect.x += 2;
            rect.y += 2;
            rect.width = (rect.width - 4).max(1);
            rect.height = (rect.height - 4).max(1);
        }
        let control = unsafe { control_by_id(app, id) };
        if !control.is_null() {
            unsafe {
                MoveWindow(control, rect.x, rect.y, rect.width, rect.height, 1);
                if matches!(
                    id,
                    ID_STAGED_LABEL
                        | ID_UNSTAGED_LABEL
                        | ID_DIFF_HEADER_STATUS
                        | ID_DIFF_HEADER_FILE
                        | ID_DIFF_HEADER_PATH
                ) {
                    InvalidateRect(control, null(), 1);
                }
            }
        }
    }
    unsafe {
        ShowWindow(
            control_by_id(app, ID_DIFF_MAP),
            if app.diff_options.whole_file {
                SW_SHOW
            } else {
                0
            },
        );
    }
    unsafe {
        let parent = GetParent(app.diff_view);
        let virtual_rect = if app.virtual_diff_active {
            let mut gutter = Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let mut diff = Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            GetWindowRect(control_by_id(app, ID_DIFF_GUTTER), &mut gutter);
            GetWindowRect(app.diff_view, &mut diff);
            let mut top_left = Point {
                x: gutter.left,
                y: gutter.top,
            };
            ScreenToClient(parent, &mut top_left);
            Some(LayoutRect {
                x: top_left.x,
                y: top_left.y,
                width: (diff.right - gutter.left).max(1),
                height: (diff.bottom - gutter.top).max(1),
            })
        } else {
            None
        };
        if let Some(rect) = virtual_rect {
            MoveWindow(app.virtual_diff, rect.x, rect.y, rect.width, rect.height, 1);
        }
        ShowWindow(
            app.diff_view,
            if app.virtual_diff_active { 0 } else { SW_SHOW },
        );
        ShowWindow(
            control_by_id(app, ID_DIFF_GUTTER),
            if app.virtual_diff_active { 0 } else { SW_SHOW },
        );
        ShowWindow(
            app.virtual_diff,
            if app.virtual_diff_active { SW_SHOW } else { 0 },
        );
    }
    unsafe {
        InvalidateRect(app.commit_message, null(), 1);
        UpdateWindow(app.commit_message);
    }
    unsafe { InvalidateRect(app.repository_tabs, null(), 0) };
    unsafe { update_file_list_scroll_extents(app) };
    unsafe { InvalidateRect(window, null(), 1) };
}

fn tcl_framed_control(id: u16) -> bool {
    matches!(id, ID_HISTORY_LIST | ID_COMMIT_MESSAGE)
}

unsafe fn draw_main_tcl_frames(window: Handle, app: &App, dc: Handle) {
    if dc.is_null() {
        return;
    }
    let high_contrast = unsafe { high_contrast_enabled() };
    let border = if high_contrast {
        unsafe { GetSysColorBrush(18) }
    } else {
        unsafe { CreateSolidBrush(0x00bf_bfbf) }
    };
    for list in [app.unstaged_list, app.staged_list] {
        let mut rect = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if unsafe { GetWindowRect(list, &mut rect) } == 0 {
            continue;
        }
        let mut first = Point {
            x: rect.left,
            y: rect.top,
        };
        let mut last = Point {
            x: rect.right,
            y: rect.bottom,
        };
        unsafe {
            ScreenToClient(window, &mut first);
            ScreenToClient(window, &mut last);
            FrameRect(
                dc,
                &Rect {
                    left: first.x - 2,
                    top: first.y - 2,
                    right: last.x + 2,
                    bottom: last.y + 2,
                },
                border,
            );
        }
    }
    let mut tabs = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut client = tabs;
    if unsafe { GetWindowRect(app.repository_tabs, &mut tabs) } != 0
        && unsafe { GetClientRect(window, &mut client) } != 0
    {
        let mut bottom = Point {
            x: tabs.left,
            y: tabs.bottom,
        };
        unsafe {
            ScreenToClient(window, &mut bottom);
            FillRect(
                dc,
                &Rect {
                    left: 4,
                    top: bottom.y,
                    right: client.right - 8,
                    bottom: bottom.y + 1,
                },
                border,
            );
        }
    }
    let diff_status = unsafe { control_by_id(app, ID_DIFF_HEADER_STATUS) };
    let diff = unsafe { control_by_id(app, ID_DIFF) };
    if !diff_status.is_null() && !diff.is_null() {
        let mut status_bounds = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let mut diff_bounds = status_bounds;
        if unsafe { GetWindowRect(diff_status, &mut status_bounds) } != 0
            && unsafe { GetWindowRect(diff, &mut diff_bounds) } != 0
        {
            let header_brush = if high_contrast {
                unsafe { GetSysColorBrush(15) }
            } else {
                unsafe { CreateSolidBrush(main_window_diff_header_color()) }
            };
            let mut first = Point {
                x: status_bounds.left,
                y: status_bounds.top,
            };
            let mut last = Point {
                x: diff_bounds.right,
                y: status_bounds.bottom,
            };
            unsafe {
                ScreenToClient(window, &mut first);
                ScreenToClient(window, &mut last);
                FillRect(
                    dc,
                    &Rect {
                        left: first.x,
                        top: first.y,
                        right: last.x,
                        bottom: last.y,
                    },
                    header_brush,
                );
                if !high_contrast {
                    DeleteObject(header_brush);
                }
            }
        }
    }
    let gutter = unsafe { control_by_id(app, ID_DIFF_GUTTER) };
    let diff = unsafe { control_by_id(app, ID_DIFF) };
    if !gutter.is_null() && !diff.is_null() {
        let mut gutter_bounds = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let mut diff_bounds = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            GetWindowRect(gutter, &mut gutter_bounds);
            GetWindowRect(diff, &mut diff_bounds);
        }
        let mut first = Point {
            x: gutter_bounds.left,
            y: gutter_bounds.top,
        };
        let mut last = Point {
            x: diff_bounds.right,
            y: diff_bounds.bottom,
        };
        unsafe {
            ScreenToClient(window, &mut first);
            ScreenToClient(window, &mut last);
        }
        let outer = Rect {
            left: first.x - 2,
            top: first.y - 2,
            right: last.x + 2,
            bottom: last.y + 2,
        };
        unsafe {
            FillRect(dc, &outer, GetSysColorBrush(15));
            FillRect(
                dc,
                &Rect {
                    left: outer.left,
                    top: outer.top,
                    right: outer.right,
                    bottom: outer.top + 1,
                },
                border,
            );
            FillRect(
                dc,
                &Rect {
                    left: outer.left,
                    top: outer.top + 1,
                    right: outer.left + 1,
                    bottom: outer.bottom,
                },
                border,
            );
            FillRect(
                dc,
                &Rect {
                    left: outer.right - 1,
                    top: outer.top,
                    right: outer.right,
                    bottom: outer.bottom,
                },
                border,
            );
            FillRect(
                dc,
                &Rect {
                    left: outer.left,
                    top: outer.bottom - 1,
                    right: outer.right,
                    bottom: outer.bottom,
                },
                border,
            );
        }
    }
    if let (Some(panes), Some(bounds)) = (app.pane_geometry, app.pane_bounds) {
        let sash = Rect {
            left: panes.file_column - 2,
            top: bounds.header_top,
            right: panes.file_column + 3,
            bottom: bounds.file_content_bottom,
        };
        unsafe {
            FillRect(dc, &sash, GetSysColorBrush(15));
        }
    }
    if !high_contrast && !border.is_null() {
        unsafe { DeleteObject(border) };
    }
}

unsafe fn update_file_list_scroll_extents(app: &App) {
    let font = app.fonts.as_ref().map_or(null_mut(), |fonts| fonts.ui);
    for (list, labels) in [
        (app.unstaged_list, app.unstaged_labels.as_slice()),
        (app.staged_list, app.staged_labels.as_slice()),
    ] {
        let dc = unsafe { GetDC(list) };
        if dc.is_null() {
            continue;
        }
        let previous = if font.is_null() {
            null_mut()
        } else {
            unsafe { SelectObject(dc, font) }
        };
        let mut extent = 0;
        let dpi = unsafe { GetDpiForWindow(list) };
        for label in labels {
            let path = label
                .split_once("  ")
                .map_or(label.as_str(), |(_, path)| path);
            let text = wide(path);
            let mut size = Point { x: 0, y: 0 };
            unsafe {
                GetTextExtentPoint32W(
                    dc,
                    text.as_ptr(),
                    text.len().saturating_sub(1) as i32,
                    &mut size,
                )
            };
            extent = extent.max(file_list_horizontal_extent(size.x, dpi));
        }
        if !previous.is_null() {
            unsafe { SelectObject(dc, previous) };
        }
        unsafe {
            ReleaseDC(list, dc);
            SendMessageW(list, LB_SETHORIZONTALEXTENT, extent.max(1) as usize, 0);
        }
    }
}

fn file_list_horizontal_extent(path_width: i32, dpi: u32) -> i32 {
    path_width.max(0) + dpi_scale(TCL_FILE_ICON_WIDTH + 15, dpi)
}

fn dpi_scale(value: i32, dpi: u32) -> i32 {
    (value * dpi.max(96) as i32 + 48) / 96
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
                ("Open Repository in New Tab...", ID_OPEN_REPOSITORY),
                (
                    "&Choose Repositories...\tCtrl+Shift+P",
                    ID_CHOOSE_REPOSITORIES,
                ),
                ("Create New Repository...", ID_CREATE_REPOSITORY),
                ("Clone Existing Repository...", ID_CLONE_REPOSITORY),
                ("Clo&se Tab", ID_CLOSE_REPOSITORY),
                ("Move Active Tab &Left", ID_REPOSITORY_TAB_LEFT),
                ("Move Active Tab &Right", ID_REPOSITORY_TAB_RIGHT),
                ("Story &Assignment...", ID_STORY_ASSIGNMENT),
                ("Group Tabs by &Story", ID_GROUP_BY_STORY),
                ("Group Tabs by &Repository", ID_GROUP_BY_REPOSITORY),
                ("&Expand All Groups", ID_EXPAND_ALL_STORIES),
                ("&Collapse All Groups", ID_COLLAPSE_ALL_STORIES),
                ("", 0),
                ("&Explore Working Copy", ID_EXPLORE),
                ("&Git Bash", ID_GIT_BASH),
                ("", 0),
                ("&Browse Branch Files...", ID_BROWSE_FILES),
                ("Bla&me Selected File", ID_BLAME),
                ("Open &Submodule in Tab", ID_OPEN_SUBMODULE),
                ("&Worktrees...", ID_WORKTREES),
                ("ADO Story &Details...", ID_STORY_DETAILS),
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
                ("&Undo\tCtrl+Z", ID_EDIT_UNDO),
                ("&Redo\tCtrl+Y", ID_EDIT_REDO),
                ("", 0),
                ("Cu&t\tCtrl+X", ID_EDIT_CUT),
                ("&Copy\tCtrl+C", ID_EDIT_COPY),
                ("&Paste\tCtrl+V", ID_EDIT_PASTE),
                ("&Delete\tDel", ID_EDIT_DELETE),
                ("", 0),
                ("Select &All\tCtrl+A", ID_EDIT_SELECT_ALL),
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
                ("Check Spelling...", ID_CHECK_SPELLING),
                ("", 0),
                ("&Rescan\tCtrl+R", ID_REFRESH),
                ("Rescan All &Tabs\tShift+F5", ID_RESCAN_ALL),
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
                ("Show &Less Context\tCtrl+-", ID_DIFF_CONTEXT_LESS),
                ("Show &More Context\tCtrl+=", ID_DIFF_CONTEXT_MORE),
                ("Always Show Entire &File", ID_DIFF_WHOLE_FILE),
                ("&Side-by-Side Diff", ID_DIFF_SIDE_BY_SIDE),
                ("Diff &Renderer", ID_DIFF_RENDERER),
                ("Ne&xt Change\tF3", ID_DIFF_NEXT),
                ("&Previous Change\tShift+F3", ID_DIFF_PREVIOUS),
                ("&Find Text...\tCtrl+F", ID_DIFF_SEARCH_COMMAND),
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
        (
            "&Help",
            &[
                ("&Last Git Error Details...", ID_SHOW_LAST_ERROR),
                ("&About Git GUI Rust", ID_ABOUT),
                ("&Online Documentation", ID_ONLINE_DOCUMENTATION),
            ],
        ),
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

unsafe fn create_main_menu(window: Handle) -> (Handle, Handle) {
    const MF_POPUP: u32 = 0x0010;
    const MF_SEPARATOR: u32 = 0x0800;
    let bar = unsafe { CreateMenu() };
    if bar.is_null() {
        return (null_mut(), null_mut());
    }
    let mut tools_popup = null_mut();
    let mut recent_popup = null_mut();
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
            if title == "&Repository" && id == ID_OPEN_REPOSITORY {
                recent_popup = unsafe { CreatePopupMenu() };
                let recent_label = wide("Open &Recent In New Tab\tCtrl+Shift+O");
                if !recent_popup.is_null() {
                    unsafe {
                        AppendMenuW(
                            popup,
                            MF_POPUP,
                            recent_popup as usize,
                            recent_label.as_ptr(),
                        )
                    };
                }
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
    (tools_popup, recent_popup)
}

thread_local! {
    static RECENT_MENU_HOOK: std::cell::Cell<(Handle, Handle, Handle)> =
        const { std::cell::Cell::new((null_mut(), null_mut(), null_mut())) };
}

fn recent_menu_check_hit(rect: Rect, point: Point, check_width: i32) -> bool {
    point.x >= rect.left
        && point.x < rect.left.saturating_add(check_width.max(0)).min(rect.right)
        && point.y >= rect.top
        && point.y < rect.bottom
}

unsafe extern "system" fn recent_menu_mouse_hook(code: i32, wparam: usize, lparam: isize) -> isize {
    const MSGF_MENU: i32 = 2;
    const SM_CXMENUCHECK: i32 = 71;
    if code == MSGF_MENU && lparam != 0 {
        let message = unsafe { &*(lparam as *const Message) };
        if message.message == WM_LBUTTONUP {
            let (_, owner, menu) = RECENT_MENU_HOOK.get();
            if !owner.is_null() && !menu.is_null() {
                for position in 0..unsafe { GetMenuItemCount(menu) } {
                    let id = unsafe { GetMenuItemID(menu, position) };
                    let index = u16::try_from(id)
                        .ok()
                        .and_then(recent_repository_command_index);
                    let mut rect = Rect {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    let dpi = unsafe { GetDpiForWindow(owner) };
                    let width = unsafe { GetSystemMetricsForDpi(SM_CXMENUCHECK, dpi) }
                        + ((8 * dpi as i32 + 95) / 96);
                    if let Some(index) = index {
                        if unsafe { GetMenuItemRect(null_mut(), menu, position as u32, &mut rect) }
                            != 0
                            && recent_menu_check_hit(rect, message.point, width)
                        {
                            let popup = unsafe { WindowFromPoint(message.point) };
                            unsafe {
                                SendMessageW(owner, WM_APP_PIN_RECENT, index, popup as isize)
                            };
                            return 1;
                        }
                    }
                }
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

unsafe fn toggle_recent_menu_pin(
    menu: Handle,
    index: usize,
    path: &str,
    git: &impl Fn() -> std::process::Command,
) -> io::Result<bool> {
    let pinned = toggle_pinned_repository_with(path, git)?;
    let flags = if pinned { 0x0008 } else { 0 };
    if unsafe {
        CheckMenuItem(
            menu,
            u32::from(RECENT_REPOSITORY_COMMAND_BASE) + index as u32,
            flags,
        )
    } == u32::MAX
    {
        return Err(io::Error::other(
            "Pin was saved, but the menu checkmark could not be updated.",
        ));
    }
    Ok(pinned)
}

unsafe fn install_recent_menu_hook(window: Handle, menu: Handle) -> io::Result<()> {
    if !RECENT_MENU_HOOK.get().0.is_null() {
        return Ok(());
    }
    let hook = unsafe {
        SetWindowsHookExW(
            -1,
            Some(recent_menu_mouse_hook),
            null_mut(),
            GetCurrentThreadId(),
        )
    };
    if hook.is_null() {
        return Err(io::Error::last_os_error());
    }
    RECENT_MENU_HOOK.set((hook, window, menu));
    Ok(())
}

unsafe fn remove_recent_menu_hook() {
    let (hook, _, _) = RECENT_MENU_HOOK.replace((null_mut(), null_mut(), null_mut()));
    if !hook.is_null() {
        unsafe { UnhookWindowsHookEx(hook) };
    }
}

unsafe fn rebuild_recent_repository_menu(app: &mut App) -> io::Result<()> {
    const MF_BYPOSITION: u32 = 0x0400;
    const MF_SEPARATOR: u32 = 0x0800;
    const MF_CHECKED: u32 = 0x0008;
    if app.recent_menu.is_null() {
        return Ok(());
    }
    let open_paths = app
        .repos
        .iter()
        .map(|repo| repo.repository.root().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let configured = read_recent_repository_paths()?;
    let limit = read_recent_repository_limit()?;
    let pinned = read_pinned_repository_paths()?;
    app.recent_repositories =
        pinned_and_recent_repository_paths(&pinned, &open_paths, &configured, limit);
    while unsafe { GetMenuItemCount(app.recent_menu) } > 0 {
        unsafe { DeleteMenu(app.recent_menu, 0, MF_BYPOSITION) };
    }
    let label = wide("Pin / Unpin Repositories...");
    unsafe {
        AppendMenuW(
            app.recent_menu,
            0,
            usize::from(ID_PIN_REPOSITORIES),
            label.as_ptr(),
        );
        AppendMenuW(app.recent_menu, MF_SEPARATOR, 0, null());
    }
    for (index, path) in app.recent_repositories.iter().enumerate() {
        let is_pinned = pinned
            .iter()
            .any(|pin| same_recent_repository_path(pin, path));
        let label = wide(&path.replace('&', "&&"));
        unsafe {
            AppendMenuW(
                app.recent_menu,
                if is_pinned { MF_CHECKED } else { 0 },
                usize::from(RECENT_REPOSITORY_COMMAND_BASE) + index,
                label.as_ptr(),
            )
        };
    }
    if app.recent_repositories.is_empty() {
        let empty = wide("No recent repositories");
        unsafe { AppendMenuW(app.recent_menu, 0x0001, 0, empty.as_ptr()) };
    }
    Ok(())
}

unsafe fn show_repository_tab_menu(window: Handle, app: &mut App, x: i32, y: i32) {
    const MF_GRAYED: u32 = 0x0001;
    const TPM_RETURNCMD: u32 = 0x0100;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }
    for (label, id, enabled) in [
        ("Open Repository...", ID_OPEN_REPOSITORY, true),
        ("Story Assignment...", ID_STORY_ASSIGNMENT, true),
        (
            if app
                .collapsed_repositories
                .contains(app.repository.common_dir())
            {
                "Expand Repository Group"
            } else {
                "Collapse Repository Group"
            },
            ID_TOGGLE_REPOSITORY_GROUP,
            app.group_by_repository,
        ),
        (
            if app
                .repo()
                .story_id
                .as_deref()
                .is_some_and(|story| app.collapsed_stories.contains(story))
            {
                "Expand Story"
            } else {
                "Collapse Story"
            },
            ID_TOGGLE_STORY_GROUP,
            app.group_by_story && app.repo().story_id.is_some(),
        ),
        ("Close Tab", ID_CLOSE_REPOSITORY, app.repos.len() > 1),
        (
            "Move Left",
            ID_REPOSITORY_TAB_LEFT,
            !app.group_by_story && !app.group_by_repository && app.active_repo > 0,
        ),
        (
            "Move Right",
            ID_REPOSITORY_TAB_RIGHT,
            !app.group_by_story
                && !app.group_by_repository
                && app.active_repo + 1 < app.repos.len(),
        ),
    ] {
        let text = wide(label);
        unsafe {
            AppendMenuW(
                menu,
                if enabled { 0 } else { MF_GRAYED },
                usize::from(id),
                text.as_ptr(),
            )
        };
    }
    let busy = app.worker.is_some() || app.repository_receiver.is_some();
    let worktree_paths = unsafe { append_worktree_submenu(&app.repository, busy, menu) };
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
    if let Some(index) = u16::try_from(selected)
        .ok()
        .and_then(worktree_menu_command_index)
    {
        if let Some(path) = worktree_paths.get(index)
            && path.as_path() != app.repository.root()
        {
            unsafe { open_worktree_tab(app, path) };
        }
    } else if selected == u32::from(ID_WORKTREES) {
        unsafe { show_worktrees(app) };
    } else if selected > 0 {
        unsafe { handle_command(app, selected as usize) };
    }
}

fn worktree_menu_command_index(command: u16) -> Option<usize> {
    (WORKTREE_MENU_COMMAND_BASE..WORKTREE_MENU_COMMAND_BASE + WORKTREE_MENU_COMMAND_COUNT as u16)
        .contains(&command)
        .then(|| usize::from(command - WORKTREE_MENU_COMMAND_BASE))
}

/// Formats a worktree as a menu item: `&` is doubled so paths are not read as
/// mnemonics, and the branch/status follows a tab so it is right-aligned.
fn worktree_menu_label(worktree: &WorktreeInfo) -> String {
    let branch = worktree.branch.as_deref().unwrap_or(if worktree.bare {
        "bare"
    } else if worktree.detached {
        "detached HEAD"
    } else {
        "unknown"
    });
    let mut label = format!("{}\t{branch}", worktree.path.display());
    if worktree.locked {
        label.push_str(" (locked)");
    }
    if worktree.prunable {
        label.push_str(" (prunable)");
    }
    label.replace('&', "&&")
}

/// Appends a "Worktrees" submenu listing the active repository's worktrees and
/// returns the paths indexed by their popup command offset.
unsafe fn append_worktree_submenu(
    repository: &Repository,
    busy: bool,
    menu: Handle,
) -> Vec<PathBuf> {
    const MF_GRAYED: u32 = 0x0001;
    const MF_CHECKED: u32 = 0x0008;
    const MF_POPUP: u32 = 0x0010;
    const MF_SEPARATOR: u32 = 0x0800;
    let mut paths = Vec::new();
    let submenu = unsafe { CreatePopupMenu() };
    if submenu.is_null() {
        return paths;
    }
    let append = |flags: u32, id: usize, label: &str| {
        let text = wide(label);
        unsafe { AppendMenuW(submenu, flags, id, text.as_ptr()) };
    };
    match repository.worktrees() {
        Ok(worktrees) if worktrees.is_empty() => append(MF_GRAYED, 0, "No worktrees"),
        Ok(worktrees) => {
            for worktree in worktrees.into_iter().take(WORKTREE_MENU_COMMAND_COUNT) {
                let current = worktree.path == repository.root();
                let openable = !worktree.bare && !worktree.prunable && worktree.path.is_dir();
                let mut flags = 0;
                if current {
                    flags |= MF_CHECKED;
                }
                if !current && (busy || !openable) {
                    flags |= MF_GRAYED;
                }
                append(
                    flags,
                    usize::from(WORKTREE_MENU_COMMAND_BASE) + paths.len(),
                    &worktree_menu_label(&worktree),
                );
                paths.push(worktree.path);
            }
        }
        Err(error) => append(
            MF_GRAYED,
            0,
            &format!("Worktrees unavailable: {error}").replace('&', "&&"),
        ),
    }
    append(MF_SEPARATOR, 0, "");
    append(
        if busy { MF_GRAYED } else { 0 },
        usize::from(ID_WORKTREES),
        "Manage Worktrees...",
    );
    let separator = wide("");
    let label = wide("&Worktrees");
    unsafe {
        AppendMenuW(menu, MF_SEPARATOR, 0, separator.as_ptr());
        AppendMenuW(menu, MF_POPUP, submenu as usize, label.as_ptr());
    }
    paths
}

unsafe fn show_tab_controls_menu(app: &mut App) {
    const MF_CHECKED: u32 = 0x0008;
    const MF_SEPARATOR: u32 = 0x0800;
    const MF_GRAYED: u32 = 0x0001;
    const TPM_RETURNCMD: u32 = 0x0100;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    const TAB_GROUP_NONE: u16 = 0x0f00;
    let button = unsafe { control_by_id(app, ID_TAB_CONTROLS) };
    let parent = unsafe { GetParent(app.staged_list) };
    let mut rect = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if button.is_null() || unsafe { GetWindowRect(button, &mut rect) } == 0 {
        return;
    }
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }
    for (label, id, checked) in [
        (
            "Repository",
            ID_GROUP_BY_REPOSITORY,
            app.group_by_repository,
        ),
        ("Story", ID_GROUP_BY_STORY, app.group_by_story),
        (
            "None",
            TAB_GROUP_NONE,
            !app.group_by_repository && !app.group_by_story,
        ),
    ] {
        let text = wide(label);
        unsafe {
            AppendMenuW(
                menu,
                if checked { MF_CHECKED } else { 0 },
                usize::from(id),
                text.as_ptr(),
            );
        }
    }
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, null()) };
    for (label, id) in [
        ("Expand All Groups", ID_EXPAND_ALL_STORIES),
        ("Collapse All Groups", ID_COLLAPSE_ALL_STORIES),
    ] {
        let text = wide(label);
        unsafe {
            AppendMenuW(
                menu,
                if app.group_by_story || app.group_by_repository {
                    0
                } else {
                    MF_GRAYED
                },
                usize::from(id),
                text.as_ptr(),
            );
        }
    }
    let selected = unsafe {
        TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            rect.left,
            rect.bottom,
            0,
            parent,
            null(),
        )
    };
    unsafe { DestroyMenu(menu) };
    match selected as u16 {
        0 => {}
        TAB_GROUP_NONE => unsafe { disable_tab_grouping(app) },
        ID_GROUP_BY_REPOSITORY if app.group_by_repository => {}
        ID_GROUP_BY_STORY if app.group_by_story => {}
        ID_GROUP_BY_REPOSITORY if app.group_by_story => {
            unsafe { toggle_story_grouping(app) };
            unsafe { toggle_repository_grouping(app) };
        }
        ID_GROUP_BY_STORY if app.group_by_repository => {
            unsafe { toggle_repository_grouping(app) };
            unsafe { toggle_story_grouping(app) };
        }
        id => unsafe { handle_command(app, usize::from(id)) },
    }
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
            append(
                &get_text(unsafe { control_by_id(app, ID_STAGE_HUNK) }),
                ID_STAGE_HUNK,
            );
            append(
                &get_text(unsafe { control_by_id(app, ID_STAGE_LINE) }),
                ID_STAGE_LINE,
            );
            separator();
            append("Revert Hunk", ID_REVERT_HUNK);
            append(
                &get_text(unsafe { control_by_id(app, ID_REVERT_LINE) }),
                ID_REVERT_LINE,
            );
            append("Undo Revert", ID_UNDO_REVERT);
            separator();
            append("Next Change\tF3", ID_DIFF_NEXT);
            append("Previous Change\tShift+F3", ID_DIFF_PREVIOUS);
            append("Find Text...\tCtrl+F", ID_DIFF_SEARCH_COMMAND);
            separator();
            append("Show Less Context", ID_DIFF_CONTEXT_LESS);
            append("Show More Context", ID_DIFF_CONTEXT_MORE);
            append("Always Show Entire File", ID_DIFF_WHOLE_FILE);
            append("Side-by-Side Diff", ID_DIFF_SIDE_BY_SIDE);
            append(
                &format!("Diff Renderer: {}", app.diff_renderer.label()),
                ID_DIFF_RENDERER,
            );
            separator();
            append("Refresh", ID_REFRESH);
            append("Copy\tCtrl+C", ID_EDIT_COPY);
            append("Select All\tCtrl+A", ID_EDIT_SELECT_ALL);
            append("Copy All", ID_COPY_DIFF_ALL);
            separator();
            append("Encoding: Default (Git/config)", ID_ENCODING_DEFAULT);
            append("Encoding: UTF-8", ID_ENCODING_UTF8);
            append("Encoding: windows-1252", ID_ENCODING_WINDOWS_1252);
            append("Encoding: windows-1255", ID_ENCODING_WINDOWS_1255);
            append("Encoding: Shift_JIS", ID_ENCODING_SHIFT_JIS);
            append("Encoding: ISO-8859-1", ID_ENCODING_ISO_8859_1);
        }
    }
    if matches!(kind, ContextMenuKind::File)
        && app
            .selected_file
            .as_ref()
            .and_then(|selection| {
                app.statuses
                    .iter()
                    .find(|status| status.path == selection.path)
            })
            .is_some_and(|status| status.is_submodule)
    {
        separator();
        append("Expand/Collapse Nested Changes", ID_TOGGLE_SUBMODULE);
        append("Open Submodule in Tab", ID_OPEN_SUBMODULE);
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
            ID_EDIT_COPY if app.virtual_diff_active => unsafe { copy_virtual_diff_selection(app) },
            ID_EDIT_SELECT_ALL if app.virtual_diff_active => unsafe {
                app.virtual_diff_text_selection = None;
                SendMessageW(app.virtual_diff, LB_SETSEL, 1, -1);
                InvalidateRect(app.virtual_diff, null(), 1);
            },
            ID_EDIT_COPY | ID_EDIT_SELECT_ALL => unsafe { edit_control(app.diff_view, id) },
            ID_COPY_DIFF_ALL => unsafe { copy_diff_all(app) },
            ID_ENCODING_DEFAULT
            | ID_ENCODING_UTF8
            | ID_ENCODING_WINDOWS_1252
            | ID_ENCODING_WINDOWS_1255
            | ID_ENCODING_SHIFT_JIS
            | ID_ENCODING_ISO_8859_1 => unsafe { set_diff_encoding(app, id) },
            _ => unsafe { handle_command(app, id as usize) },
        }
    }
}

unsafe fn open_selected_file(app: &App) {
    let Some(selection) = &app.selected_file else {
        return;
    };
    if let Err(error) = app.repository.open_working_copy_file(&selection.path) {
        set_text(app.status_text, &error.to_string());
    }
}

unsafe fn show_diff_header_menu(window: Handle, app: &mut App, x: i32, y: i32) {
    const TPM_RETURNCMD: u32 = 0x0100;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }
    for (label, id) in [
        ("Copy Path", ID_COPY_PATH),
        ("Copy Unix Path", ID_COPY_UNIX_PATH),
        ("Open", ID_OPEN_SELECTED_FILE),
    ] {
        let text = wide(label);
        unsafe { AppendMenuW(menu, 0, usize::from(id), text.as_ptr()) };
    }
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
    match selected as u16 {
        ID_COPY_PATH | ID_COPY_UNIX_PATH => unsafe {
            copy_selected_file_path(app, selected as u16 == ID_COPY_UNIX_PATH)
        },
        ID_OPEN_SELECTED_FILE => unsafe { open_selected_file(app) },
        _ => {}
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
        if (RECENT_REPOSITORY_COMMAND_BASE
            ..RECENT_REPOSITORY_COMMAND_BASE + RECENT_REPOSITORY_COMMAND_COUNT as u16)
            .contains(&id)
        {
            let enabled = app.worker.is_none()
                && app.refresh_receiver.is_none()
                && app.diff_receiver.is_none();
            unsafe { EnableMenuItem(menu, u32::from(id), if enabled { 0 } else { MF_GRAYED }) };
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
            } else if matches!(
                id,
                ID_RESCAN_ALL
                    | ID_CREATE_REPOSITORY
                    | ID_CLONE_REPOSITORY
                    | ID_DIFF_CONTEXT_LESS
                    | ID_DIFF_CONTEXT_MORE
                    | ID_DIFF_WHOLE_FILE
                    | ID_DIFF_SIDE_BY_SIDE
                    | ID_DIFF_RENDERER
                    | ID_DIFF_SEARCH_COMMAND
                    | ID_OPEN_SUBMODULE
                    | ID_TOGGLE_SUBMODULE
                    | ID_WORKTREES
                    | ID_STORY_ASSIGNMENT
                    | ID_GROUP_BY_STORY
                    | ID_GROUP_BY_REPOSITORY
                    | ID_TOGGLE_REPOSITORY_GROUP
                    | ID_EXPAND_ALL_STORIES
                    | ID_COLLAPSE_ALL_STORIES
                    | ID_REPOSITORY_TAB_LEFT
                    | ID_REPOSITORY_TAB_RIGHT
                    | ID_SHOW_LAST_ERROR
            ) {
                let enabled = match id {
                    ID_RESCAN_ALL => app.worker.is_none() && app.refresh_receiver.is_none(),
                    ID_CREATE_REPOSITORY | ID_CLONE_REPOSITORY => {
                        app.worker.is_none()
                            && app.repository_receiver.is_none()
                            && app.refresh_receiver.is_none()
                            && app.diff_receiver.is_none()
                    }
                    ID_CHOOSE_REPOSITORIES | ID_OPEN_RECENT_REPOSITORY => {
                        app.worker.is_none() && app.repository_receiver.is_none()
                    }
                    ID_DIFF_CONTEXT_LESS => {
                        app.worker.is_none() && app.diff_options.context_lines > 1
                    }
                    ID_DIFF_CONTEXT_MORE => {
                        app.worker.is_none() && app.diff_options.context_lines < 99
                    }
                    ID_DIFF_WHOLE_FILE => app.worker.is_none() && app.selected_file.is_some(),
                    ID_DIFF_SIDE_BY_SIDE => app.worker.is_none() && !app.diff_source.is_empty(),
                    ID_DIFF_RENDERER => app.worker.is_none() && app.diff_receiver.is_none(),
                    ID_DIFF_SEARCH_COMMAND => app.selected_file.is_some(),
                    ID_STORY_ASSIGNMENT
                    | ID_GROUP_BY_STORY
                    | ID_GROUP_BY_REPOSITORY
                    | ID_TOGGLE_REPOSITORY_GROUP => {
                        app.worker.is_none() && app.refresh_receiver.is_none()
                    }
                    ID_EXPAND_ALL_STORIES => {
                        active_tab_groups_can_expand(app)
                            && app.worker.is_none()
                            && app.refresh_receiver.is_none()
                    }
                    ID_COLLAPSE_ALL_STORIES => {
                        active_tab_groups_can_collapse(app)
                            && app.worker.is_none()
                            && app.refresh_receiver.is_none()
                    }
                    ID_SHOW_LAST_ERROR => app.last_diagnostic.is_some(),
                    ID_OPEN_SUBMODULE => {
                        app.worker.is_none()
                            && app
                                .selected_file
                                .as_ref()
                                .and_then(|selection| {
                                    app.statuses
                                        .iter()
                                        .find(|status| status.path == selection.path)
                                })
                                .is_some_and(|status| status.is_submodule)
                    }
                    ID_TOGGLE_SUBMODULE => {
                        app.worker.is_none()
                            && app
                                .selected_file
                                .as_ref()
                                .and_then(|selection| {
                                    app.statuses
                                        .iter()
                                        .find(|status| status.path == selection.path)
                                })
                                .is_some_and(|status| status.is_submodule)
                    }
                    ID_WORKTREES => app.worker.is_none(),
                    ID_REPOSITORY_TAB_LEFT => {
                        app.worker.is_none()
                            && !app.group_by_story
                            && !app.group_by_repository
                            && app.active_repo > 0
                    }
                    ID_REPOSITORY_TAB_RIGHT => {
                        app.worker.is_none()
                            && !app.group_by_story
                            && !app.group_by_repository
                            && app.active_repo + 1 < app.repos.len()
                    }
                    _ => true,
                };
                unsafe { EnableMenuItem(menu, u32::from(id), if enabled { 0 } else { MF_GRAYED }) };
                if id == ID_GROUP_BY_STORY {
                    unsafe {
                        CheckMenuItem(
                            menu,
                            u32::from(id),
                            if app.group_by_story { MF_CHECKED } else { 0 },
                        )
                    };
                }
                if id == ID_GROUP_BY_REPOSITORY {
                    unsafe {
                        CheckMenuItem(
                            menu,
                            u32::from(id),
                            if app.group_by_repository {
                                MF_CHECKED
                            } else {
                                0
                            },
                        )
                    };
                }
                if id == ID_DIFF_WHOLE_FILE {
                    unsafe {
                        CheckMenuItem(
                            menu,
                            u32::from(id),
                            if app.diff_options.whole_file {
                                MF_CHECKED
                            } else {
                                0
                            },
                        )
                    };
                }
                if id == ID_DIFF_SIDE_BY_SIDE {
                    unsafe {
                        CheckMenuItem(
                            menu,
                            u32::from(id),
                            if app.diff_side_by_side { MF_CHECKED } else { 0 },
                        )
                    };
                }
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
        if id == ID_DIFF_RENDERER {
            let label = wide(&format!("Diff Renderer: {}", app.diff_renderer.label()));
            unsafe { ModifyMenuW(menu, u32::from(id), 0, usize::from(id), label.as_ptr()) };
            unsafe { EnableMenuItem(menu, u32::from(id), if enabled { 0 } else { MF_GRAYED }) };
        }
    }
}

/// Runs Edit menu commands against the focused text control, as Tcl's Edit menu does.
/// Callers already hold the `App` borrow, so the virtual diff is handled with that
/// borrow rather than by re-borrowing the window's `RefCell`.
unsafe fn edit_focused_control(app: &mut App, id: u16) {
    const EM_SETSEL: u32 = 0x00b1;
    const EM_UNDO: u32 = 0x00c7;
    const EM_REDO: u32 = 0x00c8;
    const WM_CUT: u32 = 0x0300;
    const WM_COPY: u32 = 0x0301;
    const WM_PASTE: u32 = 0x0302;
    const WM_CLEAR: u32 = 0x0303;
    let focus = unsafe { GetFocus() };
    if focus.is_null() {
        return;
    }
    if app.virtual_diff_active && focus == app.virtual_diff {
        match id {
            ID_EDIT_COPY => unsafe { copy_virtual_diff_selection(app) },
            ID_EDIT_SELECT_ALL => unsafe {
                app.virtual_diff_text_selection = None;
                SendMessageW(app.virtual_diff, LB_SETSEL, 1, -1);
                InvalidateRect(app.virtual_diff, null(), 1);
            },
            _ => {}
        }
        return;
    }
    let (message, wparam, lparam) = match id {
        ID_EDIT_UNDO => (EM_UNDO, 0, 0),
        ID_EDIT_REDO => (EM_REDO, 0, 0),
        ID_EDIT_CUT => (WM_CUT, 0, 0),
        ID_EDIT_COPY => (WM_COPY, 0, 0),
        ID_EDIT_PASTE => (WM_PASTE, 0, 0),
        ID_EDIT_DELETE => (WM_CLEAR, 0, 0),
        ID_EDIT_SELECT_ALL => (EM_SETSEL, 0, -1),
        _ => return,
    };
    unsafe { SendMessageW(focus, message, wparam, lparam) };
}

unsafe fn edit_control(window: Handle, id: u16) {
    const WM_COPY: u32 = 0x0301;
    const EM_SETSEL: u32 = 0x00b1;
    let message = match id {
        ID_EDIT_COPY => WM_COPY,
        ID_EDIT_SELECT_ALL => EM_SETSEL,
        _ => return,
    };
    unsafe {
        SetFocus(window);
        SendMessageW(
            window,
            message,
            0,
            if id == ID_EDIT_SELECT_ALL { -1 } else { 0 },
        );
    }
}

unsafe fn copy_diff_all(app: &App) {
    if app.diff_side_by_side && !app.full_diff_source.is_empty() {
        if let Err(error) =
            unsafe { copy_unicode_text(GetParent(app.staged_list), &app.full_diff_source) }
        {
            set_text(app.status_text, &error.to_string());
        }
        return;
    }
    if app.virtual_diff_active {
        let text = app
            .virtual_diff_lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if let Err(error) = unsafe { copy_unicode_text(GetParent(app.staged_list), &text) } {
            set_text(app.status_text, &error.to_string());
        }
        return;
    }
    const WM_COPY: u32 = 0x0301;
    const EM_GETSEL: u32 = 0x00b0;
    const EM_SETSEL: u32 = 0x00b1;
    let mut start = 0u32;
    let mut end = 0u32;
    unsafe {
        SetFocus(app.diff_view);
        SendMessageW(
            app.diff_view,
            EM_GETSEL,
            (&mut start as *mut u32) as usize,
            (&mut end as *mut u32) as isize,
        );
        SendMessageW(app.diff_view, EM_SETSEL, 0, -1);
        SendMessageW(app.diff_view, WM_COPY, 0, 0);
        SendMessageW(app.diff_view, EM_SETSEL, start as usize, end as isize);
    }
}

unsafe fn copy_virtual_diff_selection(app: &App) {
    if let Some(text) =
        virtual_text_selection_copy(&app.virtual_diff_lines, app.virtual_diff_text_selection)
    {
        if let Err(error) = unsafe { copy_unicode_text(GetParent(app.staged_list), &text) } {
            set_text(app.status_text, &error.to_string());
        }
        return;
    }
    let count = unsafe { SendMessageW(app.virtual_diff, LB_GETSELCOUNT, 0, 0) }.max(0) as usize;
    let mut rows = vec![0i32; count.max(1)];
    let copied = unsafe {
        SendMessageW(
            app.virtual_diff,
            LB_GETSELITEMS,
            count,
            rows.as_mut_ptr() as isize,
        )
    }
    .max(0) as usize;
    let text = if app.diff_side_by_side {
        diff_lines_at_source_lines(
            &app.full_diff_source,
            rows[..copied.min(count)]
                .iter()
                .filter_map(|row| app.virtual_diff_lines.get(*row as usize))
                .flat_map(|line| {
                    [line.old_source_line, line.new_source_line]
                        .into_iter()
                        .flatten()
                }),
        )
        .join("\n")
    } else {
        rows[..copied.min(count)]
            .iter()
            .filter_map(|row| app.virtual_diff_lines.get(*row as usize))
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };
    if let Err(error) = unsafe { copy_unicode_text(GetParent(app.staged_list), &text) } {
        set_text(app.status_text, &error.to_string());
    }
}

fn diff_lines_at_source_lines(
    text: &str,
    source_lines: impl IntoIterator<Item = usize>,
) -> Vec<String> {
    let mut wanted = source_lines.into_iter().collect::<Vec<_>>();
    wanted.sort_unstable();
    wanted.dedup();
    let mut wanted = wanted.into_iter().peekable();
    let mut selected = Vec::new();
    for (line_index, line) in text.lines().enumerate() {
        let Some(&next) = wanted.peek() else {
            break;
        };
        if line_index == next {
            selected.push(line.to_owned());
            wanted.next();
        }
    }
    selected
}

fn virtual_text_selection_copy(
    lines: &[VirtualDiffLine],
    selection: Option<VirtualTextSelection>,
) -> Option<String> {
    let selection = selection?;
    let (start, end) = if selection.anchor <= selection.caret {
        (selection.anchor, selection.caret)
    } else {
        (selection.caret, selection.anchor)
    };
    if start == end {
        return None;
    }
    let mut output = String::new();
    for row in start.row..=end.row.min(lines.len().saturating_sub(1)) {
        let line = lines.get(row)?;
        let from = if row == start.row { start.byte } else { 0 }.min(line.text.len());
        let to = if row == end.row {
            end.byte
        } else {
            line.text.len()
        }
        .min(line.text.len());
        let from = if line.text.is_char_boundary(from) {
            from
        } else {
            line.text[..from]
                .char_indices()
                .last()
                .map_or(0, |(index, _)| index)
        };
        let to = if line.text.is_char_boundary(to) {
            to
        } else {
            line.text[..to]
                .char_indices()
                .last()
                .map_or(0, |(index, character)| index + character.len_utf8())
        };
        if row > start.row {
            output.push('\n');
        }
        output.push_str(&line.text[from..to]);
    }
    Some(output)
}

unsafe fn set_diff_encoding(app: &mut App, id: u16) {
    let Some(path) = app
        .selected_file
        .as_ref()
        .map(|selection| selection.path.clone())
    else {
        set_text(app.status_text, "Select a file first.");
        return;
    };
    let encoding = match id {
        ID_ENCODING_DEFAULT => None,
        ID_ENCODING_UTF8 => Some("UTF-8"),
        ID_ENCODING_WINDOWS_1252 => Some("windows-1252"),
        ID_ENCODING_WINDOWS_1255 => Some("windows-1255"),
        ID_ENCODING_SHIFT_JIS => Some("Shift_JIS"),
        ID_ENCODING_ISO_8859_1 => Some("ISO-8859-1"),
        _ => return,
    };
    if let Some(encoding) = encoding {
        app.repo_mut()
            .file_encoding_overrides
            .insert(path, encoding.to_owned());
        set_text(
            app.status_text,
            &format!("Diff encoding override: {encoding}. Partial edits are disabled."),
        );
    } else {
        app.repo_mut().file_encoding_overrides.remove(&path);
        set_text(
            app.status_text,
            "Using the default diff encoding from Git/config.",
        );
    }
    unsafe { show_selected_diff(app) };
}

unsafe fn change_diff_context(app: &mut App, more: bool) {
    let previous = app.diff_options.context_lines;
    app.diff_options.context_lines = if more {
        previous.saturating_add(1).min(99)
    } else {
        previous.saturating_sub(1).max(1)
    };
    if app.diff_options.context_lines == previous {
        return;
    }
    unsafe { show_selected_diff(app) };
    set_text(
        app.status_text,
        &format!("Diff context: {} lines.", app.diff_options.context_lines),
    );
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
    handles.apply_to_window(
        window,
        &[app.diff_view, app.virtual_diff, app.commit_message],
    );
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
        (ID_TOGGLE_SUBMODULE, BN_CLICKED) => unsafe { toggle_selected_submodule(app) },
        (ID_HISTORY_LIST, LBN_SELCHANGE) => unsafe { select_commit(app) },
        (ID_VIRTUAL_DIFF, LBN_SELCHANGE) => unsafe {
            app.virtual_diff_text_selection = None;
            app.virtual_diff_search_active = None;
            InvalidateRect(app.virtual_diff, null(), 1);
            update_actions(app);
        },
        (ID_TAB_CONTROLS, BN_CLICKED) => unsafe { show_tab_controls_menu(app) },
        (ID_EXPAND_ALL_STORIES, BN_CLICKED) => unsafe { set_all_tab_groups(app, true) },
        (ID_COLLAPSE_ALL_STORIES, BN_CLICKED) => unsafe { set_all_tab_groups(app, false) },
        (ID_STORY_DETAILS | ID_STORY_REFRESH, BN_CLICKED) => unsafe {
            start_story_details_if_needed(app, true)
        },
        (ID_BRANCH_LIST, CBN_SELCHANGE) => unsafe {
            match_selected_tracking_branch(app);
            update_actions(app);
        },
        (ID_BRANCH_NAME, EN_CHANGE) => unsafe { update_actions(app) },
        (ID_SWITCH_BRANCH, BN_CLICKED) => unsafe { switch_branch(app) },
        (ID_MERGE_BRANCH, BN_CLICKED) => unsafe { merge_branch(app) },
        (ID_CREATE_BRANCH, BN_CLICKED) => unsafe { create_branch(app) },
        (ID_DELETE_BRANCH, BN_CLICKED) => unsafe { delete_branch(app) },
        (ID_ABORT_MERGE, BN_CLICKED) => unsafe { abort_merge(app) },
        (ID_DISCARD, BN_CLICKED) => unsafe { discard_changes(app) },
        (ID_SIGN_OFF, BN_CLICKED) => unsafe { sign_off(app) },
        (ID_CHECK_SPELLING, BN_CLICKED) => unsafe { check_spelling(app) },
        (ID_COMMIT_MESSAGE, EN_CHANGE) => unsafe {
            style_commit_message(app);
            update_actions(app);
        },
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
        (ID_DIFF_SEARCH_COMMAND, BN_CLICKED) => unsafe { prompt_diff_search(app) },
        (ID_DIFF_CONTEXT_LESS, BN_CLICKED) => unsafe { change_diff_context(app, false) },
        (ID_DIFF_CONTEXT_MORE, BN_CLICKED) => unsafe { change_diff_context(app, true) },
        (ID_DIFF_WHOLE_FILE, BN_CLICKED) => unsafe { toggle_diff_whole_file(app) },
        (ID_DIFF_SIDE_BY_SIDE, BN_CLICKED) => unsafe { toggle_diff_side_by_side(app) },
        (ID_DIFF_RENDERER, BN_CLICKED) => unsafe { cycle_diff_renderer(app) },
        (ID_BROWSE_FILES, BN_CLICKED) => unsafe { show_file_browser(app) },
        (ID_OPEN_REPOSITORY, BN_CLICKED) => unsafe {
            open_repository(GetParent(app.staged_list), app)
        },
        (ID_CHOOSE_REPOSITORIES, BN_CLICKED) => unsafe { start_repository_chooser(app) },
        (ID_CREATE_REPOSITORY, BN_CLICKED) => unsafe { start_repository_operation(app, false) },
        (ID_CLONE_REPOSITORY, BN_CLICKED) => unsafe { start_repository_operation(app, true) },
        (ID_CLOSE_REPOSITORY, BN_CLICKED) => unsafe {
            close_repository(GetParent(app.staged_list), app)
        },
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
    if matches!(operation, NetworkOperation::Pull | NetworkOperation::Push) && app.merge_in_progress
    {
        set_text(
            app.status_text,
            "Finish or abort the merge before Pull or Push.",
        );
        return;
    }
    if operation == NetworkOperation::Push
        && unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED
    {
        set_text(
            app.status_text,
            "Leave Amend mode before Push so the branch tip is unambiguous.",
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
        let cancelled = token.is_cancelled();
        let _ = sender.send(WorkerResult {
            result: result.map_err(|error: io::Error| {
                if cancelled && error.kind() == io::ErrorKind::Interrupted {
                    io::Error::new(
                        io::ErrorKind::Interrupted,
                        "Git operation cancelled. Refresh completed before retrying.",
                    )
                } else {
                    error
                }
            }),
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
    if app.merge_in_progress {
        set_text(app.status_text, "Finish or abort the merge before Push.");
        return;
    }
    if unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED {
        set_text(app.status_text, "Leave Amend mode before Push.");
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
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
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
        if modal_message_is_escape(message) {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            continue;
        }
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
        max_recent_repositories,
    } = result;
    unsafe {
        start_local_mutation(
            app,
            LocalMutation::SaveOptions {
                options: updated,
                global,
                max_recent_repositories,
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
        blame_repository: None,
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
    prompt.blame_repository = None;
    let revision = get_text(prompt.revision);
    let (sender, receiver) = mpsc::channel();
    let generation = start_browser_worker(prompt, receiver, "Loading files...");
    let window_address = window as usize;
    thread::spawn(move || {
        let result = Repository::open(root).and_then(|repository| {
            if committed {
                repository
                    .tree_entries_with_submodules(revision.trim())
                    .map(|files| {
                        files
                            .into_iter()
                            .map(|file| BrowserFile {
                                path: file.path.clone(),
                                repository_path: file.repository_path.clone(),
                                repository_root: file.repository_root.clone(),
                                committed: Some(file),
                                is_submodule: false,
                            })
                            .collect()
                    })
                    .map(|mut files: Vec<BrowserFile>| {
                        for file in &mut files {
                            file.is_submodule = file
                                .committed
                                .as_ref()
                                .is_some_and(|entry| entry.is_submodule);
                        }
                        files
                    })
            } else {
                repository
                    .working_tree_files_with_submodules()
                    .map(|files| {
                        files
                            .into_iter()
                            .map(|file| BrowserFile {
                                path: file.path,
                                repository_path: file.repository_path,
                                repository_root: file.repository_root,
                                committed: None,
                                is_submodule: file.is_submodule,
                            })
                            .collect()
                    })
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
                prompt.blame_repository = None;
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
    let root = file.repository_root.clone();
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
                let submodule_path = file
                    .committed
                    .as_ref()
                    .map(|entry| &entry.repository_path)
                    .unwrap_or(&file.repository_path);
                let status = repository
                    .open_submodule(submodule_path)
                    .and_then(|nested| {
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
                repository.working_tree_file_contents(&file.repository_path)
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
    let root = file.repository_root.clone();
    let path = file.repository_path.clone();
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
    let root = committed.repository_root.clone();
    prompt.blame_repository = Some(root.clone());
    let (sender, receiver) = mpsc::channel();
    let generation = start_browser_worker(prompt, receiver, "Loading blame...");
    let window = unsafe { GetParent(prompt.preview) as usize };
    thread::spawn(move || {
        let result = Repository::open(root).and_then(|repository| {
            repository.blame_file(&committed.commit_id, &committed.repository_path)
        });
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
    let Some(repository_root) = prompt.blame_repository.clone() else {
        set_text(
            prompt.preview,
            "Load a committed file before navigating blame.",
        );
        return;
    };
    match Repository::open(repository_root).and_then(|repository| repository.blame_parent(&line)) {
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
    let Some(root) = prompt.blame_repository.clone() else {
        set_text(
            prompt.preview,
            "Load a committed file before showing history.",
        );
        return;
    };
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
    let Some(root) = prompt.blame_repository.clone() else {
        set_text(
            prompt.preview,
            "Load a committed file before showing details.",
        );
        return;
    };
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
        match_tracking: null_mut(),
        restore_tabs: null_mut(),
        max_recent: null_mut(),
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
        state.match_tracking = unsafe {
            create_control(
                window,
                "BUTTON",
                "Match selected remote branch when creating a branch",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                20,
                92,
                500,
                28,
                instance,
                OPTIONS_MATCH_TRACKING,
            )
        };
        state.warn_detached = unsafe {
            create_control(
                window,
                "BUTTON",
                "Warn before committing on a detached HEAD",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                20,
                128,
                500,
                28,
                instance,
                OPTIONS_WARN_DETACHED,
            )
        };
        state.restore_tabs = unsafe {
            create_control(
                window,
                "BUTTON",
                "Reopen tabs from last session",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                20,
                164,
                500,
                28,
                instance,
                OPTIONS_RESTORE_TABS,
            )
        };
        state.whole_file = unsafe {
            create_control(
                window,
                "BUTTON",
                "Always show the entire file in diffs",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX,
                20,
                200,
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
                246,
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
                242,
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
        state.show_untracked = checkbox("Show untracked files", 282, OPTIONS_SHOW_UNTRACKED);
        state.autosize = checkbox("Autosize file lists", 316, OPTIONS_AUTOSIZE);
        state.textconv = checkbox("Enable textconv previews", 350, OPTIONS_TEXTCONV);
        for (label, value, y, id, target) in [
            (
                "User name",
                options.user_name.clone(),
                394,
                OPTIONS_USER_NAME,
                0,
            ),
            (
                "User email",
                options.user_email.clone(),
                428,
                OPTIONS_USER_EMAIL,
                1,
            ),
            (
                "GUI merge tool",
                options.merge_tool.clone(),
                462,
                OPTIONS_MERGE_TOOL,
                2,
            ),
            (
                "Diff options",
                options.diff_opts.clone(),
                496,
                OPTIONS_DIFF_OPTS,
                3,
            ),
            (
                "Browser command",
                options.browser_command.clone(),
                530,
                OPTIONS_BROWSER,
                4,
            ),
            (
                "Branch template",
                options.new_branch_template.clone(),
                564,
                OPTIONS_BRANCH_TEMPLATE,
                5,
            ),
            (
                "Spelling dictionary",
                options.spelling_dictionary.clone(),
                598,
                OPTIONS_SPELLING,
                6,
            ),
            (
                "Commit width (0-99)",
                options.commit_message_width.to_string(),
                632,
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
        state.merge_summary = checkbox("Merge summary", 672, OPTIONS_MERGE_SUMMARY);
        state.merge_diffstat = checkbox("Merge diffstat", 706, OPTIONS_MERGE_DIFFSTAT);
        let _verbosity_label = unsafe {
            create_control(
                window,
                "STATIC",
                "Merge verbosity (1-5)",
                WS_CHILD | WS_VISIBLE,
                20,
                746,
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
                742,
                72,
                28,
                instance,
                OPTIONS_MERGE_VERBOSITY,
            )
        };
        for (control, checked) in [
            (state.prune, options.prune_during_fetch),
            (state.match_tracking, options.match_tracking_branch),
            (state.trust_mtime, options.trust_modification_time),
            (state.warn_detached, options.warn_detached_commit),
            (state.restore_tabs, options.restore_tabs),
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
            788,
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
        static_text("Maximum recent repositories (0-100)", 580, 236, 290);
        state.max_recent = edit(
            &read_recent_repository_limit()?.to_string(),
            580,
            264,
            80,
            OPTIONS_MAX_RECENT,
        );
        unsafe { EnableWindow(state.max_recent, i32::from(state.showing_global)) };
        let _save = unsafe {
            create_control(
                window,
                "BUTTON",
                "Save",
                WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                336,
                832,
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
                832,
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
            let interrupted = result
                .result
                .as_ref()
                .is_err_and(|error| error.kind() == io::ErrorKind::Interrupted);
            let message = result
                .result
                .map_err(|error| error.to_string())
                .unwrap_or_else(|error| error);
            if !success && !message.trim().is_empty() {
                app.last_diagnostic = Some(message.clone());
            }
            unsafe { update_actions(app) };
            let mut close_citool = false;
            let mut display_result_message = true;
            if matches!(&completion, Some(WorkerCompletion::AmendEntryFailed)) && !success {
                unsafe { SendMessageW(app.amend_check, BM_SETCHECK, 0, 0) };
                app.new_commit_draft = None;
                app.amend_draft = false;
                unsafe { update_commit_label(app) };
            }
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
                        app.new_commit_draft = None;
                        set_text(app.commit_message, "");
                        unsafe { SendMessageW(app.amend_check, BM_SETCHECK, 0, 0) };
                        unsafe { update_commit_label(app) };
                        close_citool = app.citool;
                    }
                    Some(WorkerCompletion::ReapplyFonts) => unsafe {
                        apply_app_fonts(app);
                    },
                    Some(WorkerCompletion::Output(output)) => {
                        if let Err(error) =
                            unsafe { diagnostic_prompt(GetParent(app.staged_list), &output) }
                        {
                            set_text(app.status_text, &error.to_string());
                        }
                    }
                    Some(WorkerCompletion::Spelling(original, issues)) => {
                        display_result_message = false;
                        let current = get_text(app.commit_message);
                        if current != original {
                            set_text(
                                app.status_text,
                                "The commit message changed. Run Check Spelling again.",
                            );
                        } else {
                            set_text(
                                app.status_text,
                                if issues.is_empty() {
                                    "No spelling issues found."
                                } else {
                                    "Select a spelling suggestion."
                                },
                            );
                            match unsafe { spelling_prompt(GetParent(app.staged_list), issues) } {
                                Ok(Some((issue, replacement))) => {
                                    match replace_spelling_issue(&current, &issue, &replacement) {
                                        Ok(message) => {
                                            set_multiline_text(app.commit_message, &message);
                                            unsafe { style_commit_message(app) };
                                            set_text(
                                                app.status_text,
                                                "Applied spelling suggestion; check again to verify.",
                                            );
                                        }
                                        Err(error) => {
                                            set_text(app.status_text, &error.to_string());
                                        }
                                    }
                                }
                                Ok(None) => {}
                                Err(error) => set_text(app.status_text, &error.to_string()),
                            }
                        }
                    }
                    Some(WorkerCompletion::Amend(message, entering)) => {
                        set_multiline_text(app.commit_message, &message);
                        unsafe { style_commit_message(app) };
                        if !entering {
                            app.new_commit_draft = None;
                        }
                    }
                    Some(WorkerCompletion::AmendEntryFailed) => {}
                    Some(WorkerCompletion::SubmoduleStatus(path, statuses)) => {
                        app.expanded_submodules.insert(path, statuses);
                        unsafe { rebuild_file_lists(app) };
                    }
                    None => {}
                }
            }
            if success && should_refresh {
                unsafe { refresh(app) };
            } else if interrupted {
                unsafe { refresh(app) };
            }
            if let Some(preview) = preview {
                unsafe { set_diff_text(app, &preview) };
            }
            if !close_citool {
                if display_result_message && !message.is_empty() {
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

unsafe fn check_spelling(app: &mut App) {
    let message = get_text(app.commit_message);
    if message.trim().is_empty() {
        set_text(
            app.status_text,
            "Enter a commit message before checking spelling.",
        );
        return;
    }
    unsafe { start_local_mutation(app, LocalMutation::CheckSpelling(message)) };
}

unsafe fn start_local_mutation(app: &mut App, mutation: LocalMutation) {
    if app.worker.is_some() {
        set_text(
            app.status_text,
            "A background Git operation is already running.",
        );
        return;
    }
    let refresh_after = !matches!(
        &mutation,
        LocalMutation::CheckSpelling(_) | LocalMutation::LoadSubmoduleStatus(_)
    );
    let status = match &mutation {
        LocalMutation::Stage(path) => format!("Staging '{}'...", path.display()),
        LocalMutation::Unstage(path) => format!("Unstaging '{}'...", path.display()),
        LocalMutation::StageSelected(paths) => {
            format!("Staging {} selected files...", paths.len())
        }
        LocalMutation::UnstageSelected(paths) => {
            format!("Unstaging {} selected files...", paths.len())
        }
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
        LocalMutation::DiscardSelected(paths) => {
            format!("Discarding changes to {} selected files...", paths.len())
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
        LocalMutation::CheckSpelling(_) => "Checking commit message spelling...".to_owned(),
        LocalMutation::PrepareAmend(_) => "Preparing amend message...".to_owned(),
        LocalMutation::LeaveAmend(_) => "Restoring new-commit draft...".to_owned(),
        LocalMutation::LoadSubmoduleStatus(path) => {
            format!("Loading nested changes in '{}'...", path.display())
        }
    };
    let root = app.repository.root().to_path_buf();
    let amend_entry = matches!(&mutation, LocalMutation::PrepareAmend(_));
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
                LocalMutation::StageSelected(paths) => {
                    for path in &paths {
                        repository.stage(path)?;
                    }
                    format!("Staged {} selected files.", paths.len())
                }
                LocalMutation::UnstageSelected(paths) => {
                    for path in &paths {
                        repository.unstage(path)?;
                    }
                    format!("Unstaged {} selected files.", paths.len())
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
                    expected_patch,
                    unstage,
                    options,
                } => {
                    repository.apply_diff_hunk_patch_with_options(
                        &path,
                        hunk_index,
                        unstage,
                        options,
                        &expected_patch,
                    )?;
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
                    expected_patch,
                    options,
                } => {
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
                LocalMutation::DiscardSelected(paths) => {
                    for path in &paths {
                        repository.discard_worktree(path)?;
                    }
                    format!("Discarded changes to {} selected files.", paths.len())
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
                    max_recent_repositories,
                } => {
                    if let Some(limit) = max_recent_repositories {
                        write_recent_repository_limit(limit)?;
                    }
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
                LocalMutation::CheckSpelling(message) => {
                    let issues = repository.spellcheck_commit_message(&message)?;
                    let count = issues.len();
                    completion = Some(WorkerCompletion::Spelling(message, issues));
                    if count == 0 {
                        "No spelling issues found.".to_owned()
                    } else {
                        format!("Found {count} possible spelling issue(s).")
                    }
                }
                LocalMutation::PrepareAmend(saved) => {
                    let message = repository.last_commit_message()?;
                    if message.is_empty() {
                        return Err(io::Error::new(
                            io::ErrorKind::NotFound,
                            "Amend requires a previous commit.",
                        ));
                    }
                    completion = Some(WorkerCompletion::Amend(message, true));
                    let _ = saved;
                    "Loaded the previous commit message for amend.".to_owned()
                }
                LocalMutation::LeaveAmend(saved) => {
                    let message = repository
                        .prepared_commit_message_after_amend(&saved)?
                        .unwrap_or(saved);
                    completion = Some(WorkerCompletion::Amend(message, false));
                    "Restored the new-commit draft.".to_owned()
                }
                LocalMutation::LoadSubmoduleStatus(path) => {
                    let nested = repository.open_submodule(&path)?;
                    let statuses = nested.status()?;
                    completion = Some(WorkerCompletion::SubmoduleStatus(path, statuses));
                    "Loaded nested submodule changes.".to_owned()
                }
            };
            Ok((message, completion))
        })();
        let (result, completion) = match result {
            Ok((message, completion)) => (Ok(message), completion),
            Err(error) => (
                Err(error),
                amend_entry.then_some(WorkerCompletion::AmendEntryFailed),
            ),
        };
        let _ = sender.send(WorkerResult {
            result,
            refresh: refresh_after,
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
        LocalBranchOperation::Create { name, .. } => format!("Creating '{name}'..."),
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
                    let local = repository.checkout_remote_tracking_branch_as_local(&branch)?;
                    Ok(format!("Created or switched to local branch '{local}'."))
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
                LocalBranchOperation::Create {
                    name,
                    tracking_start,
                } => {
                    repository.create_and_switch_branch_from(&name, tracking_start.as_deref())?;
                    Ok(format!("Created and switched to '{name}'."))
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
    let mut choices = checkout_revision_choices(&app.branches, &app.remote_branches, &app.tags);
    for choice in &mut choices {
        if let Ok(summary) = app.repository.revision_summary(&choice.reference) {
            choice.label = format!(
                "{}  —  {}  —  {} · {} · {}",
                choice.label, summary.subject, summary.author, summary.date, summary.short_hash
            );
        }
    }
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
    let selected = unsafe { SendMessageW(app.branch_list, CB_GETCURSEL, 0, 0) };
    let tracking_start = selected_branch(app, selected)
        .filter(|(_, local)| !local)
        .and_then(|(branch, _)| {
            app.repository
                .match_tracking_branch()
                .ok()
                .filter(|v| *v)
                .map(|_| branch)
        });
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
        unsafe {
            start_local_branch_operation(
                app,
                LocalBranchOperation::Create {
                    name,
                    tracking_start,
                },
            )
        };
        return;
    }

    let mut buffer = vec![0u16; length as usize + 1];
    let copied =
        unsafe { GetWindowTextW(app.branch_name, buffer.as_mut_ptr(), buffer.len() as i32) };
    let name = String::from_utf16_lossy(&buffer[..copied.max(0) as usize]);
    unsafe {
        start_local_branch_operation(
            app,
            LocalBranchOperation::Create {
                name,
                tracking_start,
            },
        )
    };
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

fn tracking_branch_name(tracking_ref: &str) -> Option<&str> {
    tracking_ref
        .strip_prefix("refs/remotes/")?
        .split_once('/')
        .map(|(_, branch)| branch)
        .filter(|branch| !branch.is_empty())
}

unsafe fn match_selected_tracking_branch(app: &App) {
    if !app.repository.match_tracking_branch().unwrap_or(false) {
        return;
    }
    let selected = unsafe { SendMessageW(app.branch_list, CB_GETCURSEL, 0, 0) };
    if let Some((branch, false)) = selected_branch(app, selected)
        && let Some(name) = tracking_branch_name(&branch)
    {
        set_text(app.branch_name, name);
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

    unsafe { start_local_mutation(app, LocalMutation::AbortMerge) };
}

unsafe fn refresh(app: &mut App) {
    unsafe { refresh_state(app, true) };
}

unsafe fn refresh_all(app: &mut App) {
    if app.refresh_receiver.is_some() {
        app.refresh_generation = app.refresh_generation.wrapping_add(1);
    }
    let generation = app.refresh_generation.wrapping_add(1);
    app.refresh_generation = generation;
    let active_repo = app.active_repo;
    let mut repository_indices = vec![active_repo];
    repository_indices.extend((0..app.repos.len()).filter(|index| *index != active_repo));
    let repositories = repository_indices
        .iter()
        .map(|index| {
            (
                *index,
                app.repos[*index].repository.clone(),
                app.repos[*index].story_override.clone(),
                app.repos[*index].amend_draft,
            )
        })
        .collect::<Vec<_>>();
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.staged_list) as usize };
    for (repository_index, repository, story_override, amend) in repositories {
        let sender = sender.clone();
        thread::spawn(move || {
            let result = load_refresh_data(&repository, story_override, amend, true);
            if sender
                .send(RefreshResult {
                    generation,
                    repository_index,
                    include_history: true,
                    result,
                })
                .is_ok()
            {
                unsafe { PostMessageW(window as Handle, WM_APP_REFRESH, generation as usize, 0) };
            }
        });
    }
    drop(sender);
    app.refresh_pending = app.repos.len();
    app.refresh_total = app.repos.len();
    app.refresh_receiver = Some(receiver);
    set_text(
        app.status_text,
        &format!("Scanning repositories 0/{}...", app.repos.len()),
    );
    unsafe { update_actions(app) };
}

unsafe fn refresh_state(app: &mut App, include_history: bool) {
    if app.refresh_receiver.is_some() {
        app.refresh_generation = app.refresh_generation.wrapping_add(1);
    }
    let generation = app.refresh_generation.wrapping_add(1);
    app.refresh_generation = generation;
    let repository = app.repository.clone();
    let story_override = app.story_override.clone();
    let amend = app.amend_draft
        || unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;
    let repository_index = app.active_repo;
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.staged_list) as usize };
    thread::spawn(move || {
        let result = load_refresh_data(&repository, story_override, amend, include_history);
        let _ = sender.send(RefreshResult {
            generation,
            repository_index,
            include_history,
            result,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_REFRESH, generation as usize, 0) };
    });
    app.refresh_pending = 1;
    app.refresh_total = 1;
    app.refresh_receiver = Some(receiver);
    set_text(app.status_text, "Scanning repository...");
    unsafe { update_actions(app) };
}

fn load_refresh_data(
    repository: &Repository,
    story_override: Option<String>,
    amend: bool,
    include_history: bool,
) -> io::Result<RefreshData> {
    let (
        snapshot,
        refs,
        remotes,
        commits,
        comment_prefix,
        amend_metadata,
        gui_options,
        tab_size,
        tags,
    ) = std::thread::scope(|scope| {
        let snapshot = scope.spawn(|| {
            if amend {
                repository.amend_snapshot_for_gui()
            } else {
                repository.snapshot_for_gui()
            }
        });
        let refs = scope.spawn(|| repository.branches_and_remote_tracking());
        let remotes = scope.spawn(|| repository.remotes());
        let commits = include_history.then(|| scope.spawn(|| repository.recent_commits(30)));
        let comment_prefix = scope.spawn(|| repository.commit_comment_prefix());
        let amend_metadata = amend.then(|| scope.spawn(|| repository.last_commit_metadata()));
        let gui_options = scope.spawn(|| {
            repository
                .gui_behavior_options()
                .map_err(|error| error.to_string())
        });
        let tab_size = scope.spawn(|| repository.tab_size().map_err(|error| error.to_string()));
        let tags = scope.spawn(|| repository.tags().map_err(|error| error.to_string()));
        (
            snapshot.join().expect("snapshot refresh worker panicked"),
            refs.join().expect("ref refresh worker panicked"),
            remotes.join().expect("remote refresh worker panicked"),
            commits.map(|worker| worker.join().expect("history refresh worker panicked")),
            comment_prefix
                .join()
                .expect("comment-prefix refresh worker panicked"),
            amend_metadata.map(|worker| worker.join().expect("amend metadata worker panicked")),
            gui_options.join().expect("GUI options worker panicked"),
            tab_size.join().expect("tab-size worker panicked"),
            tags.join().expect("tag refresh worker panicked"),
        )
    });
    let snapshot = snapshot?;
    let (branches, remote_branches) = refs?;
    let remotes = remotes?;
    let commits = commits.transpose()?;
    let comment_prefix = comment_prefix?;
    let amend_metadata = amend_metadata.transpose()?.flatten();
    let has_story = story_override.is_some() || story_id_from_branch(&snapshot.head).is_some();
    let ado_organization = if has_story {
        repository
            .ado_organization()
            .and_then(|remote| match remote {
                Some(organization) => Ok(Some(organization)),
                None => read_default_ado_organization(),
            })
            .map_err(|error| error.to_string())
    } else {
        repository
            .ado_organization()
            .map_err(|error| error.to_string())
    };
    Ok(RefreshData {
        snapshot,
        branches,
        remotes,
        remote_branches,
        commits,
        comment_prefix,
        amend_metadata,
        gui_options,
        tab_size,
        tags,
        ado_organization,
    })
}

fn apply_refresh_data_to_repository(
    repo: &mut Win32RepoState,
    include_history: bool,
    data: RefreshData,
) {
    repo.branches = data.branches;
    repo.remote_branches = data.remote_branches;
    repo.remotes = data.remotes;
    repo.current_head = data.snapshot.head;
    repo.statuses = data.snapshot.statuses;
    repo.merge_in_progress = data.snapshot.merge_in_progress;
    repo.upstream = data.snapshot.upstream;
    repo.comment_prefix = data.comment_prefix;
    repo.amend_metadata = data.amend_metadata;
    if let Ok(tags) = data.tags {
        repo.tags = tags;
    }
    update_story_identity(repo, data.ado_organization);
    if include_history {
        repo.commits = data.commits.unwrap_or_default();
    }
    if repo.merge_in_progress {
        if let Some(draft) = repo.new_commit_draft.take() {
            repo.commit_draft = draft;
        }
        repo.amend_draft = false;
    }
}

unsafe fn apply_refresh_state(app: &mut App, include_history: bool, data: RefreshData) {
    let (_, staged_label, unstaged_label) = main_window_labels();
    let previous_selection = app.selected_file.clone();
    let previous_virtual = if app.virtual_diff_restore.is_some() {
        app.virtual_diff_restore.take()
    } else if app.virtual_diff_active {
        let count = unsafe { SendMessageW(app.virtual_diff, LB_GETSELCOUNT, 0, 0) }.max(0) as usize;
        let mut rows = vec![0i32; count];
        let selected_count = unsafe {
            SendMessageW(
                app.virtual_diff,
                LB_GETSELITEMS,
                count,
                rows.as_mut_ptr() as isize,
            )
        }
        .max(0) as usize;
        rows.truncate(selected_count);
        let current = unsafe { SendMessageW(app.virtual_diff, LB_GETCURSEL, 0, 0) }.max(0) as usize;
        Some((
            unsafe { SendMessageW(app.virtual_diff, 0x018e, 0, 0) }.max(0) as usize,
            current,
            rows.into_iter().map(|row| row.max(0) as usize).collect(),
        ))
    } else {
        None
    };
    let previous_diff_position = if app.diff_restore_position.is_some() {
        app.diff_restore_position.take()
    } else {
        (!app.virtual_diff_active)
            .then(|| unsafe { diff_view_position(app.diff_view) })
            .flatten()
    };
    let RefreshData {
        snapshot,
        branches,
        remotes,
        remote_branches,
        commits,
        comment_prefix,
        amend_metadata,
        gui_options,
        tab_size,
        tags,
        ado_organization,
    } = data;
    {
        let selected_remote = selected_remote(app);
        let head = snapshot.head;
        let statuses = snapshot.statuses;
        let merge_in_progress = snapshot.merge_in_progress;
        let merge_message = snapshot.merge_message;
        let entered_merge = merge_in_progress && !app.merge_in_progress;
        app.upstream = snapshot.upstream;
        app.branches = branches;
        app.remote_branches = remote_branches;
        app.current_head = head.clone();
        app.merge_in_progress = merge_in_progress;
        app.remotes = remotes;
        app.comment_prefix = comment_prefix;
        app.amend_metadata = amend_metadata;
        app.statuses = statuses;
        update_story_identity(app.repo_mut(), ado_organization);
        unsafe { update_story_controls(app) };
        unsafe { relayout(app) };
        unsafe { rebuild_repository_tabs(app) };
        let active_submodules = app
            .statuses
            .iter()
            .filter(|status| status.is_submodule)
            .map(|status| status.path.clone())
            .collect::<std::collections::HashSet<_>>();
        app.expanded_submodules
            .retain(|path, _| active_submodules.contains(path));
        if entered_merge {
            if let Some(draft) = app.new_commit_draft.take() {
                set_multiline_text(app.commit_message, &draft);
                app.commit_draft = draft;
                unsafe { style_commit_message(app) };
            }
            app.amend_draft = false;
            unsafe { SendMessageW(app.amend_check, BM_SETCHECK, 0, 0) };
        }
        if merge_in_progress
            && let Some(message) = merge_message
            && unsafe { GetWindowTextLengthW(app.commit_message) } == 0
        {
            set_multiline_text(app.commit_message, &message);
            unsafe { style_commit_message(app) };
        }
        app.staged_indices.clear();
        app.unstaged_indices.clear();
        app.staged_nested_rows.clear();
        app.unstaged_nested_rows.clear();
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
        set_text(unsafe { control_by_id(app, ID_BRANCH_VALUE) }, &head);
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
        let options_error = match gui_options {
            Ok(options) => {
                app.commit_message_columns = options.commit_message_width;
                app.autosize_file_lists = options.autosize_file_lists;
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
        let tab_size_error = match tab_size {
            Ok(tab_size) => {
                app.diff_tab_size = usize::from(tab_size);
                None
            }
            Err(error) => {
                app.diff_tab_size = 8;
                Some(error)
            }
        };
        if options_error.is_some() {
            unsafe {
                SendMessageW(control_by_id(app, ID_PRUNE), BM_SETCHECK, 0, 0);
            }
        }
        let selected_tag = selected_tag(app);
        unsafe { SendMessageW(app.tag_list(), CB_RESETCONTENT, 0, 0) };
        let tag_error = match tags {
            Ok(tags) => {
                app.tags = tags;
                let selected_index = app
                    .tags
                    .iter()
                    .position(|tag| selected_tag.as_deref() == Some(tag));
                for tag in &app.tags {
                    let label = wide(tag);
                    unsafe {
                        SendMessageW(app.tag_list(), CB_ADDSTRING, 0, label.as_ptr() as isize)
                    };
                }
                if let Some(index) = selected_index {
                    unsafe { SendMessageW(app.tag_list(), CB_SETCURSEL, index, 0) };
                }
                None
            }
            Err(error) => {
                app.tags.clear();
                Some(error)
            }
        };
        let tool_error = unsafe { refresh_tools(app) };
        unsafe { rebuild_file_lists(app) };
        set_text(app.staged_label, staged_label);
        set_text(app.unstaged_label, unstaged_label);
        if include_history {
            app.commits = commits.unwrap_or_default();
            unsafe { SendMessageW(app.history_list, LB_RESETCONTENT, 0, 0) };
            let mut history_extent = 0;
            for commit in &app.commits {
                let display = format!(
                    "{} {} {} ({})",
                    commit.short_hash, commit.date, commit.subject, commit.author
                );
                let label = wide(&display);
                if let Some(fonts) = app.fonts.as_ref() {
                    history_extent = history_extent.max(
                        unsafe { measure_text_width(app.history_list, fonts.ui, &display) } + 8,
                    );
                }
                unsafe { SendMessageW(app.history_list, LB_ADDSTRING, 0, label.as_ptr() as isize) };
            }
            unsafe {
                SendMessageW(
                    app.history_list,
                    LB_SETHORIZONTALEXTENT,
                    history_extent.max(1) as usize,
                    0,
                );
            }
            set_text(
                app.history_label,
                &format!("Recent Commits ({})", app.commits.len()),
            );
        }
        unsafe { update_commit_label(app) };
        if let Some(error) = tag_error
            .or(tool_error)
            .or(options_error)
            .or(tab_size_error)
        {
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
                    app.statuses
                        .iter()
                        .filter(|status| status.is_staged())
                        .count(),
                    app.statuses
                        .iter()
                        .filter(|status| status.is_unstaged())
                        .count(),
                    app.tags.len()
                ),
            );
        }
        unsafe { update_actions(app) };
        set_diff_message(app, "");
        if previous_selection.is_none() {
            set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_STATUS) }, "");
            set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_FILE) }, "");
            set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_PATH) }, "");
            unsafe {
                InvalidateRect(control_by_id(app, ID_DIFF_MAP), null(), 1);
            }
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
                app.diff_restore_position = previous_diff_position;
                app.virtual_diff_restore = previous_virtual;
                unsafe { show_selected_diff(app) };
                unsafe { update_actions(app) };
            }
        }
        unsafe { style_commit_message(app) };
    }
    unsafe { start_story_details_if_needed(app, false) };
    unsafe { request_deferred_repaint(GetParent(app.staged_list)) };
}

unsafe fn start_story_details_if_needed(app: &mut App, force: bool) {
    if app.story_receiver.is_some() {
        if force {
            set_text(app.status_text, "Wait for the current ADO story lookup.");
        }
        return;
    }
    if force {
        app.show_story_details_after_load = true;
    }
    let repository_index = app.active_repo;
    let (story_id, organization) = {
        let repo = &app.repos[repository_index];
        if matches!(repo.story_details, Win32StoryDetailsState::Loading) {
            return;
        }
        if !force && !matches!(repo.story_details, Win32StoryDetailsState::Idle) {
            return;
        }
        (repo.story_id.clone(), repo.ado_organization.clone())
    };
    let (Some(story_id), Some(organization)) = (story_id, organization) else {
        let error = match &app.repos[repository_index].story_details {
            Win32StoryDetailsState::Error(error) => error.clone(),
            _ if app.repos[repository_index].story_id.is_none() => {
            "Story details require a branch such as t/12345 or story/12345."
                .to_owned()
            }
            _ => {
            "Story details require an Azure DevOps remote or a configured Azure CLI organization."
                .to_owned()
            }
        };
        app.repos[repository_index].story_details = Win32StoryDetailsState::Error(error.clone());
        if force {
            let parent = unsafe { GetParent(app.staged_list) };
            let caption = wide("ADO Story Details");
            let message = wide(&error);
            unsafe { MessageBoxW(parent, message.as_ptr(), caption.as_ptr(), 0x0000_0010) };
            app.show_story_details_after_load = false;
        }
        return;
    };
    let generation = app.story_generation.wrapping_add(1);
    app.story_generation = generation;
    app.repos[repository_index].story_details = Win32StoryDetailsState::Loading;
    unsafe { update_story_controls(app) };
    unsafe { relayout(app) };
    let (sender, receiver) = mpsc::channel();
    app.story_receiver = Some(receiver);
    let window = unsafe { GetParent(app.staged_list) as usize };
    let story_key = story_id.clone();
    let organization_key = organization.clone();
    thread::spawn(move || {
        let result = fetch_story_details(&story_key, &organization_key);
        let _ = sender.send(StoryWorkerResult {
            generation,
            repository_index,
            story_id: story_key,
            organization: organization_key,
            result,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_STORY, generation as usize, 0) };
    });
}

fn is_valid_story_id(story_id: &str) -> bool {
    !story_id.is_empty()
        && !story_id.starts_with('0')
        && story_id.bytes().all(|byte| byte.is_ascii_digit())
}

unsafe fn assign_story_to_active_repository(app: &mut App) {
    let parent = unsafe { GetParent(app.staged_list) };
    let current = app
        .story_override
        .clone()
        .unwrap_or_else(|| story_id_from_branch(&app.current_head).unwrap_or_default());
    let result = unsafe {
        named_value_prompt(
            parent,
            Vec::new(),
            "Story Assignment",
            &format!(
                "Story number for {} (blank = detect from branch). Current: {}",
                app.repository
                    .root()
                    .file_name()
                    .unwrap_or(app.repository.root().as_os_str())
                    .to_string_lossy(),
                if current.is_empty() {
                    "automatic"
                } else {
                    &current
                }
            ),
            "Save",
        )
    };
    let Some((_, value)) = result.unwrap_or_else(|error| {
        set_text(app.status_text, &error.to_string());
        None
    }) else {
        return;
    };
    let story_override = value.trim();
    if !story_override.is_empty() && !is_valid_story_id(story_override) {
        set_text(
            app.status_text,
            "Enter a positive story ID without leading zeroes.",
        );
        return;
    }
    app.story_override = (!story_override.is_empty()).then(|| story_override.to_owned());
    app.story_id = app
        .story_override
        .clone()
        .or_else(|| story_id_from_branch(&app.current_head));
    app.story_details = Win32StoryDetailsState::Idle;
    app.story_generation = app.story_generation.wrapping_add(1);
    app.story_receiver = None;
    sort_repository_tabs(app);
    unsafe { rebuild_repository_tabs(app) };
    persist_win32_session(app);
    // Manual assignments may introduce the first story on a GitHub/non-ADO remote.
    // Refresh asynchronously so the fallback Azure CLI organization is resolved
    // before the story worker starts.
    unsafe { refresh(app) };
}

unsafe fn toggle_story_grouping(app: &mut App) {
    app.group_by_story = !app.group_by_story;
    if app.group_by_story {
        app.group_by_repository = false;
        sort_repository_tabs(app);
    } else {
        restore_repository_tab_order(app);
    }
    unsafe { rebuild_repository_tabs(app) };
    unsafe { update_actions(app) };
    persist_win32_session(app);
    set_text(
        app.status_text,
        if app.group_by_story {
            "Tabs grouped and ordered by story."
        } else {
            "Story grouping disabled; tab order restored."
        },
    );
}

unsafe fn toggle_active_story_group(app: &mut App) {
    let Some(story) = effective_story_id(app.repo()) else {
        set_text(app.status_text, "Select a tab assigned to a story first.");
        return;
    };
    if !app.collapsed_stories.remove(&story) {
        app.collapsed_stories.insert(story.clone());
    }
    sort_repository_tabs(app);
    unsafe { rebuild_repository_tabs(app) };
    unsafe { update_actions(app) };
    persist_win32_session(app);
    let status = if app.collapsed_stories.contains(&story) {
        format!("Collapsed story {story}.")
    } else {
        format!("Expanded story {story}.")
    };
    set_text(app.status_text, &status);
}

fn story_ids(repos: &[Win32RepoState]) -> std::collections::HashSet<String> {
    repos.iter().filter_map(effective_story_id).collect()
}

unsafe fn toggle_active_repository_group(app: &mut App) {
    let common = app.repository.common_dir().to_path_buf();
    if !app.collapsed_repositories.remove(&common) {
        app.collapsed_repositories.insert(common.clone());
    }
    unsafe { rebuild_repository_tabs(app) };
    unsafe { update_actions(app) };
    persist_win32_session(app);
    set_text(
        app.status_text,
        if app.collapsed_repositories.contains(&common) {
            "Collapsed linked repository group."
        } else {
            "Expanded linked repository group."
        },
    );
}

unsafe fn set_all_tab_groups(app: &mut App, expanded: bool) {
    if !app.group_by_story && !app.group_by_repository {
        set_text(
            app.status_text,
            "Enable repository or story grouping first.",
        );
        return;
    }
    if app.group_by_story {
        if expanded {
            app.collapsed_stories.clear();
        } else {
            app.collapsed_stories = story_ids(&app.repos);
        }
    } else if expanded {
        app.collapsed_repositories.clear();
    } else {
        app.collapsed_repositories = app
            .repos
            .iter()
            .map(|repo| repo.repository.common_dir().to_path_buf())
            .collect();
    }
    unsafe { rebuild_repository_tabs(app) };
    unsafe { update_actions(app) };
    persist_win32_session(app);
    set_text(
        app.status_text,
        if expanded {
            "Expanded all tab groups."
        } else {
            "Collapsed all tab groups."
        },
    );
}

fn active_tab_groups_can_expand(app: &App) -> bool {
    if app.group_by_story {
        !app.collapsed_stories.is_empty()
    } else if app.group_by_repository {
        !app.collapsed_repositories.is_empty()
    } else {
        false
    }
}

fn active_tab_groups_can_collapse(app: &App) -> bool {
    if app.group_by_story {
        let mut counts = std::collections::HashMap::new();
        for story in app.repos.iter().filter_map(effective_story_id) {
            *counts.entry(story).or_insert(0usize) += 1;
        }
        counts
            .iter()
            .any(|(story, count)| *count > 1 && !app.collapsed_stories.contains(story))
    } else if app.group_by_repository {
        let mut counts = std::collections::HashMap::new();
        for common in app
            .repos
            .iter()
            .map(|repo| repo.repository.common_dir().to_path_buf())
        {
            *counts.entry(common).or_insert(0usize) += 1;
        }
        counts
            .iter()
            .any(|(common, count)| *count > 1 && !app.collapsed_repositories.contains(common))
    } else {
        false
    }
}

unsafe fn handle_story_result(app: &mut App) {
    let Some(receiver) = app.story_receiver.as_ref() else {
        return;
    };
    let completed = match receiver.try_recv() {
        Ok(completed) => completed,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => {
            app.story_receiver = None;
            if app.show_story_details_after_load {
                let parent = unsafe { GetParent(app.staged_list) };
                let message = wide("ADO story details worker disconnected.");
                let caption = wide("ADO Story Details");
                unsafe { MessageBoxW(parent, message.as_ptr(), caption.as_ptr(), 0x0000_0010) };
                app.show_story_details_after_load = false;
            }
            return;
        }
    };
    app.story_receiver = None;
    if completed.generation != app.story_generation {
        return;
    }
    let Some(repo) = app.repos.get_mut(completed.repository_index) else {
        return;
    };
    if repo.story_id.as_deref() != Some(completed.story_id.as_str())
        || repo.ado_organization.as_deref() != Some(completed.organization.as_str())
    {
        return;
    }
    let mut dialog = None;
    match completed.result {
        Ok(details) => {
            if completed.repository_index == app.active_repo && app.show_story_details_after_load {
                dialog = Some((story_details_message(&details), 0x0000_0040));
            }
            repo.story_details = Win32StoryDetailsState::Ready(details);
        }
        Err(error) => {
            if completed.repository_index == app.active_repo && app.show_story_details_after_load {
                dialog = Some((error.clone(), 0x0000_0010));
            }
            repo.story_details = Win32StoryDetailsState::Error(error);
        }
    }
    if let Some((message, kind)) = dialog {
        let parent = unsafe { GetParent(app.staged_list) };
        let caption = wide("ADO Story Details");
        let message = wide(&message);
        unsafe { MessageBoxW(parent, message.as_ptr(), caption.as_ptr(), kind) };
        app.show_story_details_after_load = false;
    }
    if completed.repository_index == app.active_repo {
        unsafe { update_story_controls(app) };
        unsafe { relayout(app) };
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
                app.refresh_pending = 0;
                app.refresh_total = 0;
                if result.repository_index != app.active_repo {
                    unsafe { update_actions(app) };
                    return;
                }
                return;
            }
            app.refresh_pending = app.refresh_pending.saturating_sub(1);
            if result.repository_index == app.active_repo {
                match result.result {
                    Ok(data) => unsafe { apply_refresh_state(app, result.include_history, data) },
                    Err(error) => unsafe { apply_refresh_error(app, error) },
                }
            } else {
                match result.result {
                    Ok(data) => {
                        if let Some(repo) = app.repos.get_mut(result.repository_index) {
                            apply_refresh_data_to_repository(repo, result.include_history, data);
                            unsafe { rebuild_repository_tabs(app) };
                        }
                    }
                    Err(error) => {
                        if let Some(repo) = app.repos.get(result.repository_index) {
                            set_text(
                                app.status_text,
                                &format!("{}: {error}", repo.repository.root().display()),
                            );
                        }
                    }
                }
            }
            if app.refresh_pending == 0 {
                app.refresh_receiver = None;
                app.refresh_total = 0;
            } else {
                let completed = app.refresh_total.saturating_sub(app.refresh_pending);
                set_text(
                    app.status_text,
                    &format!(
                        "Scanned repositories {completed}/{}; continuing...",
                        app.refresh_total
                    ),
                );
            }
            if let Some(warning) = app.startup_warning.take() {
                set_text(app.status_text, &warning);
            }
            unsafe { update_actions(app) };
        }
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => {
            app.refresh_receiver = None;
            app.refresh_pending = 0;
            app.refresh_total = 0;
            set_text(app.status_text, "Repository refresh worker disconnected.");
            unsafe { update_actions(app) };
        }
    }
}

unsafe fn handle_repository_result(app: &mut App) {
    let Some(receiver) = app.repository_receiver.as_ref() else {
        return;
    };
    match receiver.try_recv() {
        Ok(completed) => {
            app.repository_receiver = None;
            let window = unsafe { GetParent(app.staged_list) };
            let mut first_opened = None;
            let mut errors = Vec::new();
            for (path, result) in completed.results {
                match result {
                    Ok(repository) => {
                        let root = repository.root().to_string_lossy().into_owned();
                        app.recent_repositories
                            .retain(|existing| !same_recent_repository_path(existing, &root));
                        app.recent_repositories.push(root);
                        let index = app.add_repository(repository);
                        first_opened.get_or_insert(index);
                    }
                    Err(error) => errors.push(format!("{}: {error}", path.display())),
                }
            }
            if let Some(index) = first_opened {
                unsafe {
                    rebuild_repository_tabs(app);
                    relayout(app);
                    switch_repository(app, index);
                    let title = wide(&main_window_title(app.repository.root()));
                    SetWindowTextW(window, title.as_ptr());
                }
                persist_win32_session(app);
                if errors.is_empty() {
                    set_text(app.status_text, "Repositories opened.");
                } else {
                    set_text(
                        app.status_text,
                        &format!("Some repositories failed: {}", errors.join("; ")),
                    );
                }
            } else if !errors.is_empty() {
                set_text(
                    app.status_text,
                    &format!("Repository operation failed: {}", errors.join("; ")),
                );
            }
            unsafe { update_actions(app) };
        }
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => {
            app.repository_receiver = None;
            set_text(app.status_text, "Repository operation worker disconnected.");
            unsafe { update_actions(app) };
        }
    }
}

unsafe fn apply_refresh_error(app: &mut App, error: io::Error) {
    app.last_diagnostic = Some(error.to_string());
    app.statuses.clear();
    app.branches.clear();
    app.remote_branches.clear();
    app.current_head.clear();
    app.merge_in_progress = false;
    app.upstream = None;
    app.remotes.clear();
    app.tags.clear();
    app.gui_tools.clear();
    app.story_id = None;
    app.ado_organization = None;
    app.story_details = Win32StoryDetailsState::Idle;
    app.staged_indices.clear();
    app.unstaged_indices.clear();
    app.staged_nested_rows.clear();
    app.unstaged_nested_rows.clear();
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
    set_diff_message(app, "Unable to load repository state.");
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
    let worker_running = app.worker.is_some()
        || app.repository_receiver.is_some()
        || app.refresh_receiver.is_some()
        || app.diff_receiver.is_some();
    let progress = unsafe { control_by_id(app, ID_BUSY_PROGRESS) };
    if !progress.is_null() {
        const PBM_SETPOS: u32 = 0x0402;
        const PBM_SETRANGE32: u32 = 0x0406;
        unsafe {
            ShowWindow(progress, if worker_running { SW_SHOW } else { 0 });
            if app.refresh_receiver.is_some() && app.refresh_total > 0 {
                SendMessageW(progress, 0x040a, 0, 0);
                SendMessageW(progress, PBM_SETRANGE32, 0, 100);
                if let Some((_, percentage)) =
                    refresh_progress(app.refresh_total, app.refresh_pending)
                {
                    SendMessageW(progress, PBM_SETPOS, percentage, 0);
                }
            } else {
                SendMessageW(progress, 0x040a, usize::from(worker_running), 0);
            }
        }
    }
    let remote_selected = selected_remote(app).is_some();
    let file_selection = app.selected_file.is_some();
    let submodule_selection = app
        .selected_file
        .as_ref()
        .and_then(|selection| {
            app.statuses
                .iter()
                .find(|status| status.path == selection.path)
        })
        .is_some_and(|status| status.is_submodule);
    let unmerged_selection = unsafe { selected_unmerged_path(app) }.is_some();
    let partial_revert_available = unstaged_selection;
    let has_encoding_override = app.selected_file.as_ref().is_some_and(|selection| {
        app.repo()
            .file_encoding_overrides
            .contains_key(&selection.path)
    });
    let partial_actions_available = file_selection
        && !has_encoding_override
        && !unmerged_selection
        && !app.diff_is_binary
        && !app.diff_uses_textconv
        && app.diff_legacy_encoding.is_none()
        && !submodule_selection;
    let partial_hunk_available = partial_actions_available
        && unsafe { selected_diff_position(app) }
            .and_then(|position| position.hunk_index)
            .is_some();
    let selected_change_count = if partial_actions_available {
        unsafe { selected_diff_changes(app) }
            .map(|changes| changes.len())
            .unwrap_or(0)
    } else {
        0
    };
    let partial_line_available = selected_change_count > 0;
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
        (ID_OPEN_SUBMODULE, submodule_selection && !worker_running),
        (ID_TOGGLE_SUBMODULE, submodule_selection && !worker_running),
        (ID_WORKTREES, !worker_running),
        (
            ID_REPOSITORY_TAB_LEFT,
            !worker_running
                && !app.group_by_story
                && !app.group_by_repository
                && app.active_repo > 0,
        ),
        (
            ID_REPOSITORY_TAB_RIGHT,
            !worker_running
                && !app.group_by_story
                && !app.group_by_repository
                && app.active_repo + 1 < app.repos.len(),
        ),
        (
            ID_DISCARD,
            unstaged_selection && !unmerged_selection && !worker_running,
        ),
        (
            ID_CHECK_SPELLING,
            !worker_running && unsafe { GetWindowTextLengthW(app.commit_message) } > 0,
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
        (ID_STAGE_HUNK, partial_hunk_available && !worker_running),
        (ID_STAGE_LINE, partial_line_available && !worker_running),
        (
            ID_REVERT_HUNK,
            partial_revert_available && partial_hunk_available && !worker_running,
        ),
        (
            ID_REVERT_LINE,
            partial_revert_available && partial_line_available && !worker_running,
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
        (
            ID_DIFF_SIDE_BY_SIDE,
            file_selection && !worker_running && !app.diff_source.is_empty(),
        ),
        (ID_DIFF_RENDERER, !worker_running),
        (ID_USE_OURS, unmerged_selection && !worker_running),
        (ID_USE_THEIRS, unmerged_selection && !worker_running),
        (ID_MARK_RESOLVED, unmerged_selection && !worker_running),
        (ID_SHOW_BASE, unmerged_selection && !worker_running),
        (
            ID_MERGE_TOOL,
            unmerged_selection && !submodule_selection && !worker_running,
        ),
        (ID_REMOVE_REMOTE, remote_selected && !worker_running),
        (ID_ADD_REMOTE, !worker_running),
        (ID_DELETE_REMOTE_BRANCH, remote_selected && !worker_running),
        (
            ID_RESCAN_ALL,
            !worker_running && app.refresh_receiver.is_none(),
        ),
        (
            ID_EXPAND_ALL_STORIES,
            active_tab_groups_can_expand(app) && !worker_running,
        ),
        (
            ID_COLLAPSE_ALL_STORIES,
            active_tab_groups_can_collapse(app) && !worker_running,
        ),
        (ID_TAB_CONTROLS, !worker_running),
    ] {
        unsafe { EnableWindow(control_by_id(app, id), i32::from(enabled)) };
    }
    let side_by_side = unsafe { control_by_id(app, ID_DIFF_SIDE_BY_SIDE) };
    set_text(
        side_by_side,
        if app.diff_side_by_side {
            "Unified Diff"
        } else {
            "Side by Side"
        },
    );
    unsafe {
        SendMessageW(
            side_by_side,
            BM_SETCHECK,
            usize::from(app.diff_side_by_side),
            0,
        );
        InvalidateRect(side_by_side, null(), 1);
    }
    let renderer = unsafe { control_by_id(app, ID_DIFF_RENDERER) };
    set_text(
        renderer,
        &format!("Renderer: {}", app.diff_renderer.label()),
    );
    unsafe { InvalidateRect(renderer, null(), 1) };
    let (hunk_label, line_label, revert_line_label) =
        partial_action_labels(staged_selection, selected_change_count);
    set_text(unsafe { control_by_id(app, ID_STAGE_HUNK) }, hunk_label);
    if app.diff_is_binary {
        set_text(
            app.status_text,
            "Binary diff preview supports whole-file operations only.",
        );
    } else if let Some(encoding) = app.diff_legacy_encoding {
        set_text(
            app.status_text,
            &format!("{encoding} diff preview supports whole-file operations only."),
        );
    } else if app.diff_uses_textconv {
        set_text(
            app.status_text,
            "Text-converted diff supports whole-file operations only.",
        );
    } else if has_encoding_override {
        set_text(
            app.status_text,
            "Encoding override preview supports whole-file operations only.",
        );
    }
    set_text(unsafe { control_by_id(app, ID_STAGE_LINE) }, line_label);
    set_text(
        unsafe { control_by_id(app, ID_REVERT_LINE) },
        revert_line_label,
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

fn refresh_progress(total: usize, pending: usize) -> Option<(usize, usize)> {
    if total == 0 {
        return None;
    }
    let completed = total.saturating_sub(pending.min(total));
    Some((completed, completed.saturating_mul(100) / total))
}

unsafe fn select_file(app: &mut App, staged: bool) {
    let (list, indices, nested_rows) = if staged {
        (
            app.staged_list,
            &app.staged_indices,
            &app.staged_nested_rows,
        )
    } else {
        (
            app.unstaged_list,
            &app.unstaged_indices,
            &app.unstaged_nested_rows,
        )
    };
    let selected = unsafe { SendMessageW(list, LB_GETCURSEL, 0, 0) };
    let nested = selected >= 0 && nested_rows.contains(&(selected as usize));
    let selection = if selected < 0 || nested {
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
    app.diff_restore_position = None;
    app.virtual_diff_restore = None;
    app.selected_file = selection;
    unsafe { update_actions(app) };
    if nested {
        app.diff_generation = app.diff_generation.wrapping_add(1);
        app.diff_receiver = None;
        app.diff_restore_position = None;
        app.virtual_diff_restore = None;
        set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_STATUS) }, "");
        set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_FILE) }, "");
        set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_PATH) }, "");
        set_diff_message(
            app,
            "Nested submodule rows are read-only; select the parent submodule to inspect it.",
        );
        return;
    }
    unsafe { show_selected_diff(app) };
}

unsafe fn selected_file_paths(app: &App, staged: bool) -> Vec<PathBuf> {
    let (list, indices, nested_rows) = if staged {
        (
            app.staged_list,
            &app.staged_indices,
            &app.staged_nested_rows,
        )
    } else {
        (
            app.unstaged_list,
            &app.unstaged_indices,
            &app.unstaged_nested_rows,
        )
    };
    let count = unsafe { SendMessageW(list, LB_GETSELCOUNT, 0, 0) };
    if count <= 0 {
        return Vec::new();
    }
    let mut rows = vec![0isize; count as usize];
    let actual =
        unsafe { SendMessageW(list, LB_GETSELITEMS, rows.len(), rows.as_mut_ptr() as isize) };
    rows.truncate(actual.max(0) as usize);
    rows.into_iter()
        .filter_map(|row| {
            let row = usize::try_from(row).ok()?;
            if nested_rows.contains(&row) {
                return None;
            }
            indices
                .get(row)
                .and_then(|index| app.statuses.get(*index))
                .map(|status| status.path.clone())
        })
        .collect()
}

unsafe fn rebuild_file_lists(app: &mut App) {
    app.staged_indices.clear();
    app.unstaged_indices.clear();
    app.staged_labels.clear();
    app.unstaged_labels.clear();
    app.staged_nested_rows.clear();
    app.unstaged_nested_rows.clear();
    unsafe {
        SendMessageW(app.staged_list, 0x000b, 0, 0);
        SendMessageW(app.unstaged_list, 0x000b, 0, 0);
    }
    let expanded = app.expanded_submodules.clone();
    let statuses = app.statuses.clone();
    let mut staged_nested_rows = std::collections::HashSet::new();
    let mut unstaged_nested_rows = std::collections::HashSet::new();
    let mut staged_indices = Vec::new();
    let mut unstaged_indices = Vec::new();
    let mut staged_labels = Vec::new();
    let mut unstaged_labels = Vec::new();
    for (index, status) in statuses.iter().enumerate() {
        for staged in [true, false] {
            if (staged && !status.is_staged()) || (!staged && !status.is_unstaged()) {
                continue;
            }
            let (indices, labels) = if staged {
                (&mut staged_indices, &mut staged_labels)
            } else {
                (&mut unstaged_indices, &mut unstaged_labels)
            };
            indices.push(index);
            let marker = if status.is_submodule && expanded.contains_key(&status.path) {
                "−"
            } else if status.is_submodule {
                "+"
            } else {
                " "
            };
            let glyph = file_status_glyph(status, staged);
            labels.push(format!("{} {}  {}", marker, glyph, status.path.display()));
            if let Some(children) = expanded.get(&status.path) {
                for child in children {
                    let row = indices.len();
                    indices.push(index);
                    if staged {
                        staged_nested_rows.insert(row);
                    } else {
                        unstaged_nested_rows.insert(row);
                    }
                    let child_code = match (child.index_status, child.worktree_status) {
                        ('?', '?') => '?',
                        (_, 'D') => 'D',
                        (_, 'M') => 'M',
                        ('M', _) => 'S',
                        _ => ' ',
                    };
                    labels.push(format!("    {}  {}", child_code, child.path.display()));
                }
            }
        }
    }
    app.staged_indices = staged_indices;
    app.unstaged_indices = unstaged_indices;
    app.staged_labels = staged_labels;
    app.unstaged_labels = unstaged_labels;
    app.staged_nested_rows = staged_nested_rows;
    app.unstaged_nested_rows = unstaged_nested_rows;
    unsafe {
        SendMessageW(app.staged_list, LB_SETCOUNT, app.staged_labels.len(), 0);
        SendMessageW(app.unstaged_list, LB_SETCOUNT, app.unstaged_labels.len(), 0);
        SendMessageW(app.staged_list, 0x000b, 1, 0);
        SendMessageW(app.unstaged_list, 0x000b, 1, 0);
        update_actions(app);
    }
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
        set_diff_message(app, "Select a commit to view its patch.");
        return;
    };

    app.selected_file = None;
    app.diff_restore_position = None;
    let generation = app.diff_generation.wrapping_add(1);
    app.diff_generation = generation;
    let repository = app.repository.clone();
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.diff_view) as usize };
    let commit_id = commit.0;
    let commit_details = (commit.1, commit.2, commit.3, commit.4);
    thread::spawn(move || {
        let result = repository.commit_diff(&commit_id);
        let _ = sender.send(DiffWorkerResult {
            generation,
            selection: None,
            commit: Some(commit_details),
            result,
            uses_textconv: false,
            encoding: "UTF-8",
        });
        unsafe { PostMessageW(window as Handle, WM_APP_DIFF, generation as usize, 0) };
    });
    app.diff_receiver = Some(receiver);
    app.diff_is_binary = false;
    set_diff_message(app, "Loading commit...");
    unsafe { update_actions(app) };
}

unsafe fn change_index(app: &mut App, stage: bool) {
    let Some(selection) = app.selected_file.clone() else {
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
    let selected_paths = unsafe { selected_file_paths(app, !stage) };
    let mutation = if selected_paths.len() > 1 {
        if stage {
            LocalMutation::StageSelected(selected_paths)
        } else {
            LocalMutation::UnstageSelected(selected_paths)
        }
    } else if stage {
        LocalMutation::Stage(selection.path)
    } else {
        LocalMutation::Unstage(selection.path)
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
    let selected_status = app.statuses.iter().find(|status| status.path == path);
    if selected_status.is_some_and(|status| status.is_submodule) {
        set_text(
            app.status_text,
            "Submodule conflicts require Ours, Theirs, or Mark Resolved; external merge tools are not supported.",
        );
        return;
    }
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
    if app.diff_is_binary {
        set_text(
            app.status_text,
            "Binary files can only be staged or unstaged as a whole.",
        );
        return;
    }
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
    let expected_patch = match diff_hunk_patch(&app.full_diff_source, hunk_index) {
        Ok(patch) => patch,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    unsafe {
        start_local_mutation(
            app,
            LocalMutation::StageHunk {
                path: selection.path,
                hunk_index,
                expected_patch,
                unstage: selection.staged,
                options: app.diff_options,
            },
        )
    };
}

unsafe fn change_index_line(app: &mut App) {
    if app.diff_is_binary {
        set_text(
            app.status_text,
            "Binary files can only be staged or unstaged as a whole.",
        );
        return;
    }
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
    if app.diff_is_binary {
        set_text(
            app.status_text,
            "Binary files cannot be partially reverted; use Revert File.",
        );
        return;
    }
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
    let expected_patch = match diff_hunk_patch(&app.full_diff_source, hunk_index) {
        Ok(patch) => patch,
        Err(error) => {
            set_text(app.status_text, &error.to_string());
            return;
        }
    };
    unsafe {
        start_local_mutation(
            app,
            LocalMutation::RevertHunk {
                path: selection.path,
                hunk_index,
                expected_patch,
                options: app.diff_options,
            },
        )
    };
}

unsafe fn revert_line(app: &mut App) {
    if app.diff_is_binary {
        set_text(
            app.status_text,
            "Binary files cannot be partially reverted; use Revert File.",
        );
        return;
    }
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
    if app.virtual_diff_active {
        let row = unsafe { SendMessageW(app.virtual_diff, LB_GETCURSEL, 0, 0) }.max(0) as usize;
        let source_line = {
            let line = app.virtual_diff_lines.get(row)?;
            line.new_source_line.or(line.old_source_line)?
        };
        return diff_position_at_source_line(&app.diff_source, source_line);
    }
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
    if !app.diff_side_by_side {
        return diff_position_at_utf16(&app.diff_source, unsafe {
            rich_edit_position_to_crlf(app.diff_view, start as usize)
        });
    }
    let line = unsafe { SendMessageW(app.diff_view, 0x00c9, start as usize, 0) }.max(0) as usize;
    let display = app.diff_display_lines.get(line)?;
    let source_line = display.new_source_line.or(display.old_source_line)?;
    diff_position_at_source_line(&app.diff_source, source_line)
}

unsafe fn selected_diff_changes(app: &App) -> Option<Vec<(usize, String)>> {
    if app.virtual_diff_active {
        let count = unsafe { SendMessageW(app.virtual_diff, LB_GETSELCOUNT, 0, 0) }.max(0) as usize;
        let mut rows = vec![0i32; count.max(1)];
        let copied = unsafe {
            SendMessageW(
                app.virtual_diff,
                LB_GETSELITEMS,
                count,
                rows.as_mut_ptr() as isize,
            )
        }
        .max(0) as usize;
        let changes = diff_changes_at_source_lines(
            &app.diff_source,
            virtual_diff_selected_source_lines(&app.virtual_diff_lines, &rows[..copied.min(count)]),
        );
        return (!changes.is_empty()).then_some(changes);
    }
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
    if !app.diff_side_by_side {
        return diff_changes_in_utf16_range(
            &app.diff_source,
            unsafe { rich_edit_position_to_crlf(app.diff_view, start as usize) },
            unsafe { rich_edit_position_to_crlf(app.diff_view, end as usize) },
        );
    }
    const EM_LINEFROMCHAR: u32 = 0x00c9;
    let first =
        unsafe { SendMessageW(app.diff_view, EM_LINEFROMCHAR, start as usize, 0) }.max(0) as usize;
    let last =
        unsafe { SendMessageW(app.diff_view, EM_LINEFROMCHAR, end as usize, 0) }.max(0) as usize;
    let mut source_lines = Vec::new();
    for line in app
        .diff_display_lines
        .get(first..=last.min(app.diff_display_lines.len().saturating_sub(1)))?
    {
        if let Some(index) = line.old_source_line {
            source_lines.push(index);
        }
        if let Some(index) = line.new_source_line
            && line.old_source_line != line.new_source_line
        {
            source_lines.push(index);
        }
    }
    let changes = diff_changes_at_source_lines(&app.diff_source, source_lines);
    (!changes.is_empty()).then_some(changes)
}

unsafe fn rich_edit_position_to_crlf(control: Handle, position: usize) -> usize {
    const EM_LINEFROMCHAR: u32 = 0x00c9;
    let line = unsafe { SendMessageW(control, EM_LINEFROMCHAR, position, 0) }.max(0) as usize;
    position + line
}

/// Returns the sorted, de-duplicated diff source lines behind the selected virtual rows.
fn virtual_diff_selected_source_lines(lines: &[VirtualDiffLine], rows: &[i32]) -> Vec<usize> {
    let mut source_lines = rows
        .iter()
        .filter_map(|row| usize::try_from(*row).ok().and_then(|row| lines.get(row)))
        .flat_map(|line| {
            [line.old_source_line, line.new_source_line]
                .into_iter()
                .flatten()
        })
        .collect::<Vec<_>>();
    source_lines.sort_unstable();
    source_lines.dedup();
    source_lines
}

unsafe fn navigate_diff_change(app: &App, next: bool) {
    const EM_LINEFROMCHAR: u32 = 0x00c9;
    const EM_LINEINDEX: u32 = 0x00bb;
    if app.virtual_diff_active {
        let current = unsafe { SendMessageW(app.virtual_diff, LB_GETCURSEL, 0, 0) }.max(0) as usize;
        let changes = app
            .virtual_diff_lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                matches!(
                    line.style,
                    Some(DiffLineStyle::Addition | DiffLineStyle::Removal)
                ) || matches!(
                    line.right_style,
                    Some(DiffLineStyle::Addition | DiffLineStyle::Removal)
                )
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let target = if next {
            changes
                .iter()
                .copied()
                .find(|index| *index > current)
                .or_else(|| changes.first().copied())
        } else {
            changes
                .iter()
                .copied()
                .rev()
                .find(|index| *index < current)
                .or_else(|| changes.last().copied())
        };
        if let Some(target) = target {
            unsafe {
                SendMessageW(app.virtual_diff, LB_SETSEL, 0, -1);
                SendMessageW(app.virtual_diff, LB_SETCURSEL, target, 0);
                SendMessageW(app.virtual_diff, LB_SETSEL, 1, target as isize);
                SendMessageW(app.virtual_diff, 0x0197, target.saturating_sub(2), 0);
            }
        }
        return;
    }
    let text = get_text(app.diff_view);
    let mut caret = 0i32;
    unsafe { SendMessageW(app.diff_view, EM_GETSEL, &mut caret as *mut i32 as usize, 0) };
    let current_line = unsafe { SendMessageW(app.diff_view, EM_LINEFROMCHAR, caret as usize, 0) };
    let target_line = if app.diff_side_by_side {
        let changed = diff_changed_source_lines(&app.diff_source);
        let changes = app
            .diff_display_lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                [line.old_source_line, line.new_source_line]
                    .into_iter()
                    .flatten()
                    .any(|source_line| changed.get(source_line).copied().unwrap_or(false))
            })
            .map(|(line, _)| line as isize)
            .collect::<Vec<_>>();
        if next {
            changes
                .iter()
                .copied()
                .find(|line| *line > current_line)
                .or_else(|| changes.first().copied())
        } else {
            changes
                .iter()
                .copied()
                .rev()
                .find(|line| *line < current_line)
                .or_else(|| changes.last().copied())
        }
    } else {
        target_diff_change_line(&text, current_line, next)
    };
    let Some(target_line) = target_line else {
        return;
    };
    let caret = unsafe { SendMessageW(app.diff_view, EM_LINEINDEX, target_line as usize, 0) };
    unsafe {
        SendMessageW(app.diff_view, EM_SETSEL, caret as usize, caret);
        const EM_SCROLLCARET: u32 = 0x00b7;
        SendMessageW(app.diff_view, EM_SCROLLCARET, 0, 0);
        let first_visible = SendMessageW(app.diff_view, EM_GETFIRSTVISIBLELINE, 0, 0);
        if first_visible < target_line.saturating_sub(2) {
            SendMessageW(
                app.diff_view,
                EM_LINESCROLL,
                0,
                target_line - first_visible - 2,
            );
        }
        PostMessageW(GetParent(app.diff_view), WM_APP_GUTTER, 0, 0);
    }
}

fn diff_change_block_positions(text: &str) -> Vec<isize> {
    let mut in_hunk = false;
    let mut in_change = false;
    let mut blocks = Vec::new();
    for (line_number, raw_line) in text.split('\n').enumerate() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.starts_with("@@ ") {
            in_hunk = true;
            in_change = false;
            continue;
        }
        let changed = in_hunk
            && ((line.starts_with('+') && !line.starts_with("+++ "))
                || (line.starts_with('-') && !line.starts_with("--- ")));
        if changed && !in_change {
            blocks.push(line_number as isize);
        }
        in_change = changed;
    }
    blocks
}

fn target_diff_change_line(text: &str, current_line: isize, next: bool) -> Option<isize> {
    let changes = diff_change_block_positions(text);
    if next {
        changes
            .iter()
            .copied()
            .find(|line| *line > current_line)
            .or_else(|| changes.first().copied())
    } else {
        changes
            .iter()
            .copied()
            .rev()
            .find(|line| *line < current_line)
            .or_else(|| changes.last().copied())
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

impl DiffLineStyle {
    const ALL: [Self; 3] = [Self::Hunk, Self::Addition, Self::Removal];

    /// Foreground and background `COLORREF`s (0x00BBGGRR) shared by the native Rich Edit,
    /// RTF stream, and virtual renderers.
    fn colors(self, high_contrast: bool) -> (u32, u32) {
        if high_contrast {
            return unsafe { (GetSysColor(8), GetSysColor(5)) };
        }
        match self {
            Self::Hunk => (0x0099_2f6b, 0x00f2_dee8),
            Self::Addition => (0x0000_6400, 0x00e6_ffe6),
            Self::Removal => (0x0000_00b4, 0x00e6_e6ff),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct DiffDisplayLine {
    old_source_line: Option<usize>,
    new_source_line: Option<usize>,
    split_at: Option<usize>,
}

struct VirtualDiffLine {
    text: String,
    gutter: String,
    style: Option<DiffLineStyle>,
    right_style: Option<DiffLineStyle>,
    inline_change: Option<(usize, usize)>,
    right_inline_change: Option<(usize, usize)>,
    split_at: Option<usize>,
    old_source_line: Option<usize>,
    new_source_line: Option<usize>,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct VirtualTextPosition {
    row: usize,
    byte: usize,
}

#[derive(Clone, Copy, Debug)]
struct VirtualTextSelection {
    anchor: VirtualTextPosition,
    caret: VirtualTextPosition,
    dragging: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct DiffRendererPosition {
    row: usize,
    character: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct DiffRendererSelection {
    anchor: DiffRendererPosition,
    caret: DiffRendererPosition,
}

struct DiffRender {
    text: String,
    utf16_len: usize,
    formats: Vec<(usize, usize, DiffLineStyle)>,
    lines: Vec<DiffDisplayLine>,
}

impl DiffRender {
    fn append(&mut self, text: &str) {
        self.utf16_len += text.encode_utf16().count();
        self.text.push_str(text);
    }

    fn append_char(&mut self, character: char) {
        self.utf16_len += character.len_utf16();
        self.text.push(character);
    }
}

type DiffSideLine = (usize, String, usize, bool);

/// Expands tabs to spaces with stops every `tab_size` columns starting at `origin`,
/// matching Tcl's diff tab stops for display-only text.
fn expand_diff_tabs(text: &str, origin: usize, tab_size: usize) -> String {
    let tab_size = tab_size.max(1);
    if !text.contains('\t') {
        return text.to_owned();
    }
    let mut output = String::with_capacity(text.len() + tab_size);
    let mut column = 0usize;
    for character in text.chars() {
        if character == '\t' {
            let next = next_diff_tab_stop(column, origin, tab_size);
            output.extend(std::iter::repeat_n(' ', next - column));
            column = next;
        } else {
            output.push(character);
            column += 1;
        }
    }
    output
}

/// Display width in columns of `text` after `expand_diff_tabs`, without allocating.
fn diff_tab_columns(text: &str, origin: usize, tab_size: usize) -> usize {
    let tab_size = tab_size.max(1);
    text.chars().fold(0, |column, character| {
        if character == '\t' {
            next_diff_tab_stop(column, origin, tab_size)
        } else {
            column + 1
        }
    })
}

fn next_diff_tab_stop(column: usize, origin: usize, tab_size: usize) -> usize {
    if column < origin {
        origin
    } else {
        origin + ((column - origin) / tab_size + 1) * tab_size
    }
}

fn inline_changed_ranges(
    left: &str,
    right: &str,
) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
    let left_len = left.chars().count();
    let right_len = right.chars().count();
    let prefix = left
        .chars()
        .zip(right.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = left
        .chars()
        .rev()
        .zip(right.chars().rev())
        .take_while(|(a, b)| a == b)
        .count()
        .min(left_len.saturating_sub(prefix))
        .min(right_len.saturating_sub(prefix));
    (
        prefix..left_len.saturating_sub(suffix),
        prefix..right_len.saturating_sub(suffix),
    )
}

fn chars_to_utf16(text: &str, count: usize) -> usize {
    text.chars().take(count).map(char::len_utf16).sum()
}

fn char_range_to_byte_range(
    text: &str,
    range: std::ops::Range<usize>,
    max_chars: usize,
) -> Option<(usize, usize)> {
    let start = range.start.min(max_chars);
    let end = range.end.min(max_chars);
    if start >= end {
        return None;
    }
    let start_byte = text
        .char_indices()
        .nth(start)
        .map_or(text.len(), |(offset, _)| offset);
    let end_byte = text
        .char_indices()
        .nth(end)
        .map_or(text.len(), |(offset, _)| offset);
    Some((start_byte, end_byte))
}

fn diff_line_similarity(left: &str, right: &str) -> f32 {
    let left = left.trim();
    let right = right.trim();
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let left_len = left.chars().count();
    let right_len = right.chars().count();
    let common_prefix = left
        .chars()
        .zip(right.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let common_suffix = left
        .chars()
        .rev()
        .zip(right.chars().rev())
        .take_while(|(a, b)| a == b)
        .count()
        .min(left_len.saturating_sub(common_prefix))
        .min(right_len.saturating_sub(common_prefix));
    ((common_prefix + common_suffix) as f32) / (left_len.max(right_len) as f32)
}

fn flush_side_by_side_change_block(
    render: &mut DiffRender,
    removals: &mut Vec<DiffSideLine>,
    additions: &mut Vec<DiffSideLine>,
    left_width: usize,
) {
    let mut used_additions = vec![false; additions.len()];
    let large = removals.len() > 256 || additions.len() > 256;
    for (removal_index, removal) in removals.drain(..).enumerate() {
        let pair = if large {
            (removal_index < additions.len()).then_some(removal_index)
        } else {
            additions
                .iter()
                .enumerate()
                .filter(|(index, _)| !used_additions[*index])
                .map(|(index, addition)| (index, diff_line_similarity(&removal.1, &addition.1)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .filter(|(_, score)| *score >= 0.2)
                .map(|(index, _)| index)
        };
        if let Some(index) = pair {
            used_additions[index] = true;
            push_side_by_side_row(
                render,
                Some(removal),
                Some(std::mem::replace(
                    &mut additions[index],
                    (0, String::new(), 0, false),
                )),
                left_width,
                " │ ",
            );
        } else {
            push_side_by_side_row(render, Some(removal), None, left_width, " │ ");
        }
    }
    for (index, addition) in additions.drain(..).enumerate() {
        if !used_additions[index] {
            push_side_by_side_row(render, None, Some(addition), left_width, " │ ");
        }
    }
}

fn diff_hunk_line_numbers(header: &str) -> Option<(usize, usize)> {
    let mut ranges = header.split_whitespace();
    let _ = ranges.next()?;
    let old = ranges
        .next()?
        .trim_start_matches('-')
        .split(',')
        .next()?
        .parse()
        .ok()?;
    let new = ranges
        .next()?
        .trim_start_matches('+')
        .split(',')
        .next()?
        .parse()
        .ok()?;
    Some((old, new))
}

fn push_side_by_side_row(
    render: &mut DiffRender,
    left: Option<(usize, String, usize, bool)>,
    right: Option<(usize, String, usize, bool)>,
    left_width: usize,
    separator: &str,
) {
    const CONTENT_PREFIX_LEN: usize = 7;
    let start = render.utf16_len;
    let row_start = render.text.len();
    let left_text = left
        .as_ref()
        .map(|(_, text, number, _)| format!("{number:>5}  {text}"))
        .unwrap_or_default();
    let right_text = right
        .as_ref()
        .map(|(_, text, number, _)| format!("{number:>5}  {text}"))
        .unwrap_or_default();
    let left_text = left_text.chars().take(left_width).collect::<String>();
    let left_padding = " ".repeat(left_width.saturating_sub(left_text.chars().count()));
    render.append(&left_text);
    render.append(&left_padding);
    render.append(separator);
    let split_at = render.text.len() - row_start;
    let right_start = render.utf16_len;
    render.append(&right_text);
    render.append_char('\n');
    let inline_prefix = match (left.as_ref(), right.as_ref()) {
        (Some((_, left, _, true)), Some((_, right, _, true))) => {
            Some(inline_changed_ranges(left, right))
        }
        _ => None,
    };
    let (left_content_start, left_content_end, right_content_start, right_content_end) =
        if let Some((left_range, right_range)) = inline_prefix {
            (
                left_range.start + CONTENT_PREFIX_LEN,
                left_range.end + CONTENT_PREFIX_LEN,
                right_range.start + CONTENT_PREFIX_LEN,
                right_range.end + CONTENT_PREFIX_LEN,
            )
        } else {
            let left_len = left
                .as_ref()
                .map_or(0, |(_, text, _, _)| text.encode_utf16().count());
            let right_len = right
                .as_ref()
                .map_or(0, |(_, text, _, _)| text.encode_utf16().count());
            (
                CONTENT_PREFIX_LEN,
                CONTENT_PREFIX_LEN + left_len,
                CONTENT_PREFIX_LEN,
                CONTENT_PREFIX_LEN + right_len,
            )
        };
    if left.as_ref().is_some_and(|(_, _, _, changed)| *changed)
        && left_content_start < left_content_end
    {
        render.formats.push((
            start + chars_to_utf16(&left_text, left_content_start),
            start + chars_to_utf16(&left_text, left_content_end),
            DiffLineStyle::Removal,
        ));
    }
    if right.as_ref().is_some_and(|(_, _, _, changed)| *changed)
        && right_content_start < right_content_end
    {
        render.formats.push((
            right_start + chars_to_utf16(&right_text, right_content_start),
            right_start + chars_to_utf16(&right_text, right_content_end),
            DiffLineStyle::Addition,
        ));
    }
    render.lines.push(DiffDisplayLine {
        old_source_line: left.as_ref().map(|(index, _, _, _)| *index),
        new_source_line: right.as_ref().map(|(index, _, _, _)| *index),
        split_at: Some(split_at),
    });
}

#[cfg(test)]
fn side_by_side_diff_render(text: &str) -> DiffRender {
    side_by_side_diff_render_with_tab_size(text, 8)
}

fn side_by_side_diff_render_with_tab_size(text: &str, tab_size: usize) -> DiffRender {
    let text = diff_display_text(text);
    let source_lines = text.lines().collect::<Vec<_>>();
    let left_width = source_lines
        .iter()
        .filter(|line| {
            line.starts_with(['-', ' ', '+'])
                && !line.starts_with("--- ")
                && !line.starts_with("+++ ")
        })
        .map(|line| 7 + diff_tab_columns(line.get(1..).unwrap_or_default(), 0, tab_size))
        .max()
        .unwrap_or(48)
        .clamp(32, 96);
    let mut render = DiffRender {
        text: String::new(),
        utf16_len: 0,
        formats: Vec::new(),
        lines: Vec::new(),
    };
    let mut old_line = 0usize;
    let mut new_line = 0usize;
    let mut pending_removals = Vec::new();
    let mut pending_additions = Vec::new();
    let flush_changes = |render: &mut DiffRender,
                         removals: &mut Vec<DiffSideLine>,
                         additions: &mut Vec<DiffSideLine>| {
        flush_side_by_side_change_block(render, removals, additions, left_width);
    };
    for (source_index, source) in source_lines.into_iter().enumerate() {
        if source.starts_with("@@ ") {
            flush_changes(&mut render, &mut pending_removals, &mut pending_additions);
            let start = render.utf16_len;
            render.append(source);
            render.append_char('\n');
            render.formats.push((
                start,
                start + source.encode_utf16().count(),
                DiffLineStyle::Hunk,
            ));
            render.lines.push(DiffDisplayLine {
                old_source_line: Some(source_index),
                new_source_line: Some(source_index),
                split_at: None,
            });
            if let Some((old, new)) = diff_hunk_line_numbers(source) {
                old_line = old;
                new_line = new;
            }
        } else if source.starts_with('-') && !source.starts_with("--- ") {
            pending_removals.push((
                source_index,
                expand_diff_tabs(&source[1..], 0, tab_size),
                old_line,
                true,
            ));
            old_line += 1;
        } else if source.starts_with('+') && !source.starts_with("+++ ") {
            pending_additions.push((
                source_index,
                expand_diff_tabs(&source[1..], 0, tab_size),
                new_line,
                true,
            ));
            new_line += 1;
        } else if source.starts_with(' ') {
            flush_changes(&mut render, &mut pending_removals, &mut pending_additions);
            let content = expand_diff_tabs(&source[1..], 0, tab_size);
            push_side_by_side_row(
                &mut render,
                Some((source_index, content.clone(), old_line, false)),
                Some((source_index, content, new_line, false)),
                left_width,
                " │ ",
            );
            old_line += 1;
            new_line += 1;
        } else {
            flush_changes(&mut render, &mut pending_removals, &mut pending_additions);
            render.append(source);
            render.append_char('\n');
            render.lines.push(DiffDisplayLine::default());
        }
    }
    flush_changes(&mut render, &mut pending_removals, &mut pending_additions);
    render
}

fn guaranteed_side_by_side_virtual(text: &str, format_limit: usize) -> bool {
    let changed_lines = text
        .lines()
        .skip_while(|line| !line.starts_with("@@ "))
        .filter(|line| {
            (line.starts_with('+') && !line.starts_with("+++ "))
                || (line.starts_with('-') && !line.starts_with("--- "))
        })
        .count();
    changed_lines > format_limit.saturating_mul(2)
}

struct DirectVirtualSideLine<'a> {
    source_index: usize,
    text: std::borrow::Cow<'a, str>,
    number: usize,
    changed: bool,
}

impl<'a> DirectVirtualSideLine<'a> {
    fn new(
        source_index: usize,
        text: &'a str,
        number: usize,
        changed: bool,
        tab_size: usize,
    ) -> Self {
        Self {
            source_index,
            text: if text.contains('\t') {
                std::borrow::Cow::Owned(expand_diff_tabs(text, 0, tab_size))
            } else {
                std::borrow::Cow::Borrowed(text)
            },
            number,
            changed,
        }
    }

    fn empty() -> Self {
        Self {
            source_index: 0,
            text: std::borrow::Cow::Borrowed(""),
            number: 0,
            changed: false,
        }
    }
}

fn side_by_side_virtual_lines_direct(
    source: &str,
    display: &str,
    tab_size: usize,
) -> Vec<VirtualDiffLine> {
    let display_offset = source
        .lines()
        .position(|line| line.starts_with("@@ "))
        .unwrap_or(0);
    let source_lines = display.lines().collect::<Vec<_>>();
    let left_width = source_lines
        .iter()
        .filter(|line| {
            line.starts_with(['-', ' ', '+'])
                && !line.starts_with("--- ")
                && !line.starts_with("+++ ")
        })
        .map(|line| 7 + diff_tab_columns(line.get(1..).unwrap_or_default(), 0, tab_size))
        .max()
        .unwrap_or(48)
        .clamp(32, 96);
    let mut output = Vec::with_capacity(source_lines.len());
    let mut pending_removals = Vec::new();
    let mut pending_additions = Vec::new();
    let mut old_line = 0usize;
    let mut new_line = 0usize;

    let flush = |output: &mut Vec<VirtualDiffLine>,
                 removals: &mut Vec<DirectVirtualSideLine<'_>>,
                 additions: &mut Vec<DirectVirtualSideLine<'_>>| {
        let mut used = vec![false; additions.len()];
        let large = removals.len() > 256 || additions.len() > 256;
        for (removal_index, removal) in removals.drain(..).enumerate() {
            let pair = if large {
                (removal_index < additions.len()).then_some(removal_index)
            } else {
                additions
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| !used[*index])
                    .map(|(index, addition)| {
                        (index, diff_line_similarity(&removal.text, &addition.text))
                    })
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .filter(|(_, score)| *score >= 0.2)
                    .map(|(index, _)| index)
            };
            if let Some(index) = pair {
                used[index] = true;
                output.push(side_by_side_virtual_row_direct(
                    Some(removal),
                    Some(std::mem::replace(
                        &mut additions[index],
                        DirectVirtualSideLine::empty(),
                    )),
                    left_width,
                    display_offset,
                ));
            } else {
                output.push(side_by_side_virtual_row_direct(
                    Some(removal),
                    None,
                    left_width,
                    display_offset,
                ));
            }
        }
        for (index, addition) in additions.drain(..).enumerate() {
            if !used[index] {
                output.push(side_by_side_virtual_row_direct(
                    None,
                    Some(addition),
                    left_width,
                    display_offset,
                ));
            }
        }
    };

    for (source_index, source) in source_lines.into_iter().enumerate() {
        if source.starts_with("@@ ") {
            flush(&mut output, &mut pending_removals, &mut pending_additions);
            output.push(VirtualDiffLine {
                text: source.to_owned(),
                gutter: String::new(),
                style: Some(DiffLineStyle::Hunk),
                right_style: None,
                inline_change: None,
                right_inline_change: None,
                split_at: None,
                old_source_line: Some(display_offset + source_index),
                new_source_line: Some(display_offset + source_index),
            });
            if let Some((old, new)) = diff_hunk_line_numbers(source) {
                old_line = old;
                new_line = new;
            }
        } else if source.starts_with('-') && !source.starts_with("--- ") {
            pending_removals.push(DirectVirtualSideLine::new(
                source_index,
                &source[1..],
                old_line,
                true,
                tab_size,
            ));
            old_line += 1;
        } else if source.starts_with('+') && !source.starts_with("+++ ") {
            pending_additions.push(DirectVirtualSideLine::new(
                source_index,
                &source[1..],
                new_line,
                true,
                tab_size,
            ));
            new_line += 1;
        } else if source.starts_with(' ') {
            flush(&mut output, &mut pending_removals, &mut pending_additions);
            let content =
                DirectVirtualSideLine::new(source_index, &source[1..], old_line, false, tab_size);
            output.push(side_by_side_virtual_row_direct(
                Some(DirectVirtualSideLine::new(
                    source_index,
                    &source[1..],
                    old_line,
                    false,
                    tab_size,
                )),
                Some(content),
                left_width,
                display_offset,
            ));
            old_line += 1;
            new_line += 1;
        } else {
            flush(&mut output, &mut pending_removals, &mut pending_additions);
            output.push(VirtualDiffLine {
                text: source.to_owned(),
                gutter: String::new(),
                style: None,
                right_style: None,
                inline_change: None,
                right_inline_change: None,
                split_at: None,
                old_source_line: Some(display_offset + source_index),
                new_source_line: Some(display_offset + source_index),
            });
        }
    }
    flush(&mut output, &mut pending_removals, &mut pending_additions);
    output
}

fn side_by_side_virtual_row_direct(
    left: Option<DirectVirtualSideLine<'_>>,
    right: Option<DirectVirtualSideLine<'_>>,
    left_width: usize,
    display_offset: usize,
) -> VirtualDiffLine {
    use std::fmt::Write as _;

    let estimated_right = right.as_ref().map_or(0, |line| 7 + line.text.len());
    let mut text = String::with_capacity(left_width + " │ ".len() + estimated_right);
    let mut left_columns = 0;
    if let Some(line) = left.as_ref() {
        let _ = write!(text, "{:>5}  ", line.number);
        left_columns = 7;
        for character in line.text.chars().take(left_width - left_columns) {
            text.push(character);
            left_columns += 1;
        }
    }
    text.extend(std::iter::repeat_n(' ', left_width - left_columns));
    text.push_str(" │ ");
    let split_at = text.len();
    if let Some(line) = right.as_ref() {
        let _ = write!(text, "{:>5}  {}", line.number, line.text);
    }
    let (inline_change, right_inline_change) = match (left.as_ref(), right.as_ref()) {
        (Some(left), Some(right)) if left.changed && right.changed => {
            let (left_range, right_range) =
                inline_changed_ranges(left.text.as_ref(), right.text.as_ref());
            (
                char_range_to_byte_range(
                    left.text.as_ref(),
                    left_range,
                    left_width.saturating_sub(7),
                )
                .map(|(start, end)| (7 + start, 7 + end)),
                char_range_to_byte_range(right.text.as_ref(), right_range, usize::MAX)
                    .map(|(start, end)| (split_at + 7 + start, split_at + 7 + end)),
            )
        }
        _ => (None, None),
    };
    VirtualDiffLine {
        text,
        gutter: String::new(),
        style: left
            .as_ref()
            .and_then(|line| line.changed.then_some(DiffLineStyle::Removal)),
        right_style: right
            .as_ref()
            .and_then(|line| line.changed.then_some(DiffLineStyle::Addition)),
        inline_change,
        right_inline_change,
        split_at: Some(split_at),
        old_source_line: left.map(|line| display_offset + line.source_index),
        new_source_line: right.map(|line| display_offset + line.source_index),
    }
}

#[cfg(test)]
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

fn diff_position_at_source_line(text: &str, selected_line: usize) -> Option<DiffPosition> {
    let mut hunk_index = None;
    let mut hunk_count = 0;
    let mut change_count = 0;
    for (line_index, line) in text.lines().enumerate() {
        if line.starts_with("@@ ") {
            hunk_index = Some(hunk_count);
            hunk_count += 1;
        }
        let is_change = hunk_index.is_some()
            && ((line.starts_with('+') && !line.starts_with("+++ "))
                || (line.starts_with('-') && !line.starts_with("--- ")));
        if line_index == selected_line {
            return Some(DiffPosition {
                hunk_index,
                change: is_change.then(|| (change_count, line.to_owned())),
            });
        }
        if is_change {
            change_count += 1;
        }
    }
    None
}

/// Marks which diff source lines are stageable `+`/`-` changes, in one pass.
fn diff_changed_source_lines(text: &str) -> Vec<bool> {
    let mut in_hunk = false;
    text.lines()
        .map(|line| {
            if line.starts_with("@@ ") {
                in_hunk = true;
            }
            in_hunk
                && ((line.starts_with('+') && !line.starts_with("+++ "))
                    || (line.starts_with('-') && !line.starts_with("--- ")))
        })
        .collect()
}

/// Resolves selected diff source lines to partial-staging changes in a single pass, so
/// large selections stay linear in the diff size instead of rescanning it per line.
fn diff_changes_at_source_lines(
    text: &str,
    source_lines: impl IntoIterator<Item = usize>,
) -> Vec<(usize, String)> {
    let mut wanted = source_lines.into_iter().collect::<Vec<_>>();
    wanted.sort_unstable();
    wanted.dedup();
    let mut wanted = wanted.into_iter().peekable();
    let mut in_hunk = false;
    let mut change_count = 0;
    let mut changes = Vec::new();
    for (line_index, line) in text.lines().enumerate() {
        let Some(&next) = wanted.peek() else {
            break;
        };
        if line.starts_with("@@ ") {
            in_hunk = true;
        }
        let is_change = in_hunk
            && ((line.starts_with('+') && !line.starts_with("+++ "))
                || (line.starts_with('-') && !line.starts_with("--- ")));
        if line_index == next {
            wanted.next();
            if is_change {
                changes.push((change_count, line.to_owned()));
            }
        }
        if is_change {
            change_count += 1;
        }
    }
    changes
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
    let Some(selection) = app.selected_file.clone() else {
        set_text(app.status_text, "Select an unstaged file first.");
        return;
    };
    if selection.staged {
        set_text(app.status_text, "Select an unstaged file to discard it.");
        return;
    }
    let paths = unsafe { selected_file_paths(app, false) };
    let prompt_text = if paths.len() > 1 {
        format!(
            "Discard unstaged changes to {} selected files? This cannot be undone.",
            paths.len()
        )
    } else {
        format!(
            "Discard unstaged changes to '{}'? This cannot be undone.",
            selection.path.display()
        )
    };
    let prompt = wide(&prompt_text);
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

    let mutation = if paths.len() > 1 {
        LocalMutation::DiscardSelected(paths)
    } else {
        LocalMutation::Discard(selection.path)
    };
    unsafe { start_local_mutation(app, mutation) };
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
                unsafe { style_commit_message(app) };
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
        unsafe { control_by_id(app, ID_COMMIT_LABEL) },
        &active_commit_message_label(
            amend,
            app.merge_in_progress,
            app.commits.is_empty(),
            app.amend_metadata.as_ref(),
        ),
    );
    set_text(
        unsafe { control_by_id(app, ID_COMMIT) },
        if amend { "Amend" } else { "Commit" },
    );
}

unsafe fn toggle_amend(app: &mut App) {
    unsafe { update_commit_label(app) };
    let amend = unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;
    unsafe { update_actions(app) };
    if app.worker.is_some() {
        set_text(app.status_text, "Wait for the current Git operation.");
        unsafe { SendMessageW(app.amend_check, BM_SETCHECK, usize::from(!amend), 0) };
        unsafe { update_commit_label(app) };
        return;
    }
    if amend {
        if app.merge_in_progress || app.commits.is_empty() {
            set_text(
                app.status_text,
                if app.merge_in_progress {
                    "Cannot amend while a merge is in progress."
                } else {
                    "Amend requires a previous commit."
                },
            );
            unsafe { SendMessageW(app.amend_check, BM_SETCHECK, 0, 0) };
            unsafe { update_commit_label(app) };
            return;
        }
        let saved = get_text(app.commit_message);
        app.repo_mut().new_commit_draft = Some(saved.clone());
        unsafe { start_local_mutation(app, LocalMutation::PrepareAmend(saved)) };
    } else if let Some(saved) = app.repo().new_commit_draft.clone() {
        set_multiline_text(app.commit_message, &saved);
        unsafe { style_commit_message(app) };
        unsafe { start_local_mutation(app, LocalMutation::LeaveAmend(saved)) };
    }
}

unsafe fn show_selected_diff(app: &mut App) {
    let Some(selection) = app.selected_file.clone() else {
        set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_STATUS) }, "");
        set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_FILE) }, "");
        set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_PATH) }, "");
        set_diff_message(app, "");
        return;
    };
    let status = app
        .statuses
        .iter()
        .find(|status| status.path == selection.path)
        .map(|status| file_status_description(status, selection.staged))
        .unwrap_or_else(|| "Changed".to_owned());
    set_text(
        unsafe { control_by_id(app, ID_DIFF_HEADER_STATUS) },
        &status,
    );
    set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_FILE) }, "File:");
    set_text(
        unsafe { control_by_id(app, ID_DIFF_HEADER_PATH) },
        &selected_file_path_text(app.repository.root(), &selection.path, false),
    );
    let generation = app.diff_generation.wrapping_add(1);
    app.diff_generation = generation;
    let repository = app.repository.clone();
    let options = app.diff_options;
    let encoding_override = app
        .repo()
        .file_encoding_overrides
        .get(&selection.path)
        .cloned();
    let worker_selection = selection;
    let amend = unsafe { SendMessageW(app.amend_check, BM_GETCHECK, 0, 0) } == BST_CHECKED;
    let (sender, receiver) = mpsc::channel();
    let window = unsafe { GetParent(app.diff_view) as usize };
    thread::spawn(move || {
        let details =
            repository.diff_text_details(&worker_selection.path, encoding_override.as_deref());
        let (result, uses_textconv, encoding) = match details {
            Ok((uses_textconv, encoding)) => {
                let result = if amend && worker_selection.staged {
                    repository.amend_diff_with_encoding(
                        &worker_selection.path,
                        options,
                        encoding_override.as_deref(),
                    )
                } else if worker_selection.index_status == '?' && !worker_selection.staged {
                    repository.untracked_diff_with_encoding(
                        &worker_selection.path,
                        options,
                        encoding_override.as_deref(),
                    )
                } else {
                    repository.diff_with_encoding(
                        &worker_selection.path,
                        worker_selection.staged,
                        options,
                        encoding_override.as_deref(),
                    )
                };
                (result, uses_textconv, encoding)
            }
            Err(error) => (Err(error), false, "UTF-8"),
        };
        let _ = sender.send(DiffWorkerResult {
            generation,
            selection: Some(worker_selection),
            commit: None,
            result,
            uses_textconv,
            encoding,
        });
        unsafe { PostMessageW(window as Handle, WM_APP_DIFF, generation as usize, 0) };
    });
    app.diff_receiver = Some(receiver);
    app.diff_is_binary = false;
    app.diff_uses_textconv = false;
    app.diff_legacy_encoding = None;
    let restore = app.virtual_diff_restore.take();
    set_diff_message(app, "Loading diff...");
    app.virtual_diff_restore = restore;
    unsafe { update_actions(app) };
}

unsafe fn handle_diff_result(app: &mut App) {
    let Some(receiver) = app.diff_receiver.as_ref() else {
        return;
    };
    match receiver.try_recv() {
        Ok(result) => {
            if result.generation != app.diff_generation {
                app.diff_receiver = None;
                return;
            }
            app.diff_receiver = None;
            if let Some(expected) = result.selection.as_ref() {
                let current = app.selected_file.as_ref();
                if current.is_none_or(|selection| {
                    selection.path != expected.path || selection.staged != expected.staged
                }) {
                    set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_STATUS) }, "");
                    set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_FILE) }, "");
                    set_text(unsafe { control_by_id(app, ID_DIFF_HEADER_PATH) }, "");
                    unsafe { update_actions(app) };
                    return;
                }
            }
            let uses_textconv = result.uses_textconv;
            let encoding = result.encoding;
            let commit = result.commit;
            match result.result {
                Ok(diff) if diff.is_empty() => {
                    app.diff_is_binary = false;
                    app.diff_uses_textconv = uses_textconv;
                    app.diff_legacy_encoding = (encoding != "UTF-8").then_some(encoding);
                    set_diff_message(app, "No diff for this selection.")
                }
                Ok(diff) => {
                    app.diff_is_binary = diff_is_binary(&diff);
                    app.diff_uses_textconv = uses_textconv;
                    app.diff_legacy_encoding = (encoding != "UTF-8").then_some(encoding);
                    unsafe { set_diff_text(app, &diff) };
                }
                Err(error) => set_diff_message(app, &error.to_string()),
            }
            if let Some((short_hash, subject, author, date)) = commit {
                set_text(
                    app.status_text,
                    &format!("{short_hash}  {subject}  ({author}, {date})"),
                );
            }
            if let Some(position) = app.diff_restore_position.take() {
                unsafe { restore_diff_view_position(app.diff_view, position) };
            }
            unsafe { update_actions(app) };
        }
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => {
            app.diff_receiver = None;
            set_diff_message(app, "Diff worker disconnected.");
            unsafe { update_actions(app) };
        }
    }
}

fn diff_is_binary(diff: &str) -> bool {
    diff.lines().any(|line| {
        (line.starts_with("Binary files ") && line.ends_with(" differ"))
            || line.starts_with("GIT binary patch")
    })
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

const TCL_FILE_ICON_WIDTH: i32 = 14;
const TCL_FILE_ICON_HEIGHT: i32 = 15;

unsafe fn draw_file_list_item(app: &App, draw: &DrawItemStruct) {
    const ODS_SELECTED: u32 = 0x0001;
    const TRANSPARENT: i32 = 1;
    let item = draw.item_id as usize;
    let label = if draw.control_id as u16 == ID_STAGED_LIST {
        app.staged_labels.get(item)
    } else {
        app.unstaged_labels.get(item)
    };
    let Some(label) = label else {
        return;
    };
    let selected = draw.item_state & ODS_SELECTED != 0;
    let focused = unsafe { GetFocus() } == draw.item_window;
    let nested = (draw.control_id as u16 == ID_STAGED_LIST
        && app.staged_nested_rows.contains(&item))
        || (draw.control_id as u16 == ID_UNSTAGED_LIST && app.unstaged_nested_rows.contains(&item));
    let high_contrast = unsafe { high_contrast_enabled() };
    let background = if high_contrast {
        unsafe { GetSysColor(if selected { 13 } else { 5 }) }
    } else if selected {
        file_list_selection_colors(focused).0
    } else if nested {
        0x00f2_f2_f2
    } else {
        0x00ff_ffff
    };
    let brush = unsafe { CreateSolidBrush(background) };
    unsafe { FillRect(draw.dc, &draw.item_rect, brush) };
    if !brush.is_null() {
        unsafe { DeleteObject(brush) };
    }

    let (status_text, path) = label
        .split_once("  ")
        .map_or((label.as_str(), ""), |(prefix, path)| (prefix, path));
    let tree_marker = status_text.chars().next().unwrap_or(' ');
    let status = status_text.split_whitespace().last().unwrap_or(" ");
    let icon_color = if high_contrast {
        unsafe { GetSysColor(if selected { 14 } else { 8 }) }
    } else {
        match status.chars().next().unwrap_or(' ') {
            '?' => 0x001fb3d6,
            'A' => 0x00239b4e,
            'D' => 0x00484ad1,
            'R' | 'C' => 0x00ae57bb,
            'U' | '!' => 0x001f45d8,
            _ => 0x000aa3df,
        }
    };
    let dpi = unsafe { GetDpiForWindow(draw.item_window) };
    let icon_width = dpi_scale(TCL_FILE_ICON_WIDTH, dpi);
    let icon_height = dpi_scale(TCL_FILE_ICON_HEIGHT, dpi);
    let icon_left = file_list_icon_left(draw.item_rect.left, nested, dpi)
        + if matches!(tree_marker, '+' | '−') {
            icon_width
        } else {
            0
        };
    let icon = Rect {
        left: icon_left,
        top: draw.item_rect.top
            + ((draw.item_rect.bottom - draw.item_rect.top - icon_height) / 2).max(0),
        right: icon_left + icon_width,
        bottom: draw.item_rect.top
            + ((draw.item_rect.bottom - draw.item_rect.top - icon_height) / 2).max(0)
            + icon_height,
    };
    let outline = if selected {
        0x0020_2020
    } else if high_contrast {
        unsafe { GetSysColor(18) }
    } else {
        0x0020_2020
    };
    unsafe {
        let page = icon;
        let page_background = if selected {
            file_list_selection_colors(focused).0
        } else {
            0x00ff_ffff
        };
        let page_brush = CreateSolidBrush(page_background);
        FillRect(draw.dc, &page, page_brush);
        DeleteObject(page_brush);
        let outline_brush = CreateSolidBrush(outline);
        for edge in [
            Rect {
                left: page.left,
                top: page.top,
                right: page.right - 4,
                bottom: page.top + 1,
            },
            Rect {
                left: page.left,
                top: page.top,
                right: page.left + 1,
                bottom: page.bottom,
            },
            Rect {
                left: page.right - 1,
                top: page.top + 4,
                right: page.right,
                bottom: page.bottom,
            },
            Rect {
                left: page.left,
                top: page.bottom - 1,
                right: page.right,
                bottom: page.bottom,
            },
        ] {
            FillRect(draw.dc, &edge, outline_brush);
        }
        let fold = ((page.right - 5).max(page.left)) as i32;
        for offset in 0..4 {
            FillRect(
                draw.dc,
                &Rect {
                    left: fold + offset,
                    top: page.top + offset,
                    right: fold + offset + 1,
                    bottom: page.top + offset + 1,
                },
                outline_brush,
            );
        }
        FillRect(
            draw.dc,
            &Rect {
                left: fold,
                top: page.top + 4,
                right: fold + 1,
                bottom: page.top + 7,
            },
            outline_brush,
        );
        FillRect(
            draw.dc,
            &Rect {
                left: fold,
                top: page.top + 4,
                right: page.right,
                bottom: page.top + 5,
            },
            outline_brush,
        );
        DeleteObject(outline_brush);
        SetBkMode(draw.dc, TRANSPARENT);
        SetTextColor(
            draw.dc,
            if high_contrast {
                GetSysColor(if selected { 14 } else { 8 })
            } else if selected {
                file_list_selection_colors(focused).1
            } else if nested {
                0x0060_6060
            } else {
                icon_color
            },
        );
    }
    let previous_font = app.fonts.as_ref().and_then(|font| {
        let handle = if font.icon.is_null() {
            font.ui
        } else {
            font.icon
        };
        (!handle.is_null()).then(|| unsafe { SelectObject(draw.dc, handle) })
    });
    let status = wide(status);
    unsafe {
        if matches!(tree_marker, '+' | '−') {
            let marker = wide(&tree_marker.to_string());
            SetTextColor(
                draw.dc,
                if selected {
                    file_list_selection_colors(focused).1
                } else {
                    0x0060_6060
                },
            );
            TextOutW(
                draw.dc,
                draw.item_rect.left + 3,
                draw.item_rect.top + 2,
                marker.as_ptr(),
                1,
            );
        }
        let y = icon.top + 1;
        let x = icon.left + 3;
        TextOutW(draw.dc, x, y, status.as_ptr(), (status.len() - 1) as i32);
        if let Some(font) = app.fonts.as_ref()
            && !font.ui.is_null()
        {
            SelectObject(draw.dc, font.ui);
        } else if let Some(font) = previous_font {
            SelectObject(draw.dc, font);
        }
        SetTextColor(
            draw.dc,
            if high_contrast {
                GetSysColor(if selected { 14 } else { 8 })
            } else if selected {
                file_list_selection_colors(focused).1
            } else if nested {
                0x0060_6060
            } else {
                0x0000_0000
            },
        );
        let path = wide(path);
        TextOutW(
            draw.dc,
            icon.right + 5,
            draw.item_rect.top + 3,
            path.as_ptr(),
            (path.len() - 1) as i32,
        );
    }
}

fn file_list_selection_colors(focused: bool) -> (u32, u32) {
    if focused {
        (0x00c5_6a00, 0x00ff_ffff)
    } else {
        (0x00d3_d3_d3, 0x0000_0000)
    }
}

fn file_list_icon_left(item_left: i32, nested: bool, dpi: u32) -> i32 {
    item_left + dpi_scale(if nested { 23 } else { 5 }, dpi)
}

unsafe fn draw_colored_header(draw: &DrawItemStruct) {
    let (staged_color, unstaged_color) = main_window_header_colors();
    let (color, text_color) = match draw.control_id as u16 {
        ID_STAGED_LABEL => (staged_color, 0x0000_0000),
        ID_UNSTAGED_LABEL => (unstaged_color, 0x0000_0000),
        ID_DIFF_HEADER_PATH => (main_window_diff_header_color(), 0x00ff_0000),
        _ => (main_window_diff_header_color(), 0x0000_0000),
    };
    let mut rect = draw.item_rect;
    let high_contrast = unsafe { high_contrast_enabled() };
    let brush = if high_contrast {
        unsafe { GetSysColorBrush(15) }
    } else {
        unsafe { CreateSolidBrush(color) }
    };
    if !brush.is_null() {
        unsafe { FillRect(draw.dc, &rect, brush) };
        if !high_contrast {
            unsafe { DeleteObject(brush) };
        }
    }
    let font = unsafe { SendMessageW(draw.item_window, WM_GETFONT, 0, 0) } as Handle;
    let previous_font = if font.is_null() {
        null_mut()
    } else {
        unsafe { SelectObject(draw.dc, font) }
    };
    unsafe {
        SetBkMode(draw.dc, 1);
        SetTextColor(
            draw.dc,
            if high_contrast {
                GetSysColor(18)
            } else {
                text_color
            },
        );
    }
    let text = wide(&get_text(draw.item_window));
    rect = colored_header_text_rect(draw.control_id as u16, rect);
    unsafe {
        DrawTextW(
            draw.dc,
            text.as_ptr(),
            text.len().saturating_sub(1) as i32,
            &mut rect,
            0x0004 | 0x0020 | 0x0800 | 0x8000,
        );
    }
    if !previous_font.is_null() {
        unsafe { SelectObject(draw.dc, previous_font) };
    }
}

unsafe fn draw_virtual_diff_item(app: &App, draw: &DrawItemStruct) {
    const ODS_SELECTED: u32 = 0x0001;
    const ODS_FOCUS: u32 = 0x0010;
    const TRANSPARENT: i32 = 1;
    const COLOR_HIGHLIGHT: i32 = 13;
    const COLOR_HIGHLIGHTTEXT: i32 = 14;
    const COLOR_GRAYTEXT: i32 = 17;
    let Some(line) = app.virtual_diff_lines.get(draw.item_id as usize) else {
        return;
    };
    let selected = draw.item_state & ODS_SELECTED != 0;
    let high_contrast = unsafe { high_contrast_enabled() };
    let colors = |style: Option<DiffLineStyle>| virtual_diff_colors(style, high_contrast);
    let base_style = if line.inline_change.is_some() {
        None
    } else {
        line.style
    };
    let right_base_style = if line.right_inline_change.is_some() {
        None
    } else {
        line.right_style
    };
    let (foreground, background) = if selected {
        if high_contrast {
            unsafe {
                (
                    GetSysColor(COLOR_HIGHLIGHTTEXT),
                    GetSysColor(COLOR_HIGHLIGHT),
                )
            }
        } else {
            let (background, foreground) =
                file_list_selection_colors(unsafe { GetFocus() } == draw.item_window);
            (foreground, background)
        }
    } else {
        colors(base_style)
    };
    fill_solid(draw.dc, &draw.item_rect, background);
    let font = app.fonts.as_ref().map_or(null_mut(), |fonts| fonts.diff);
    let previous = if font.is_null() {
        null_mut()
    } else {
        unsafe { SelectObject(draw.dc, font) }
    };
    unsafe {
        SetBkMode(draw.dc, TRANSPARENT);
        SetTextColor(
            draw.dc,
            if !high_contrast {
                0x0088_8888
            } else if selected {
                foreground
            } else {
                GetSysColor(COLOR_GRAYTEXT)
            },
        );
    }
    let gutter = wide(&line.gutter);
    unsafe {
        TextOutW(
            draw.dc,
            draw.item_rect.left + 5,
            draw.item_rect.top,
            gutter.as_ptr(),
            gutter.len().saturating_sub(1) as i32,
        );
        SetTextColor(draw.dc, foreground);
    }
    let text_x = draw.item_rect.left
        + if app.diff_side_by_side {
            5
        } else {
            unsafe { virtual_diff_gutter_width_for_dc(draw.dc, GetDpiForWindow(draw.item_window)) }
        };
    let tabs = unsafe { VirtualDiffTabs::for_dc(draw.dc, text_x, app.diff_tab_size) };
    let text_selection = virtual_text_selection_for_row(
        app.virtual_diff_text_selection,
        app.virtual_diff_lines.len(),
        draw.item_id as usize,
        line.text.len(),
    );
    let search_ranges = virtual_diff_line_match_ranges(&line.text, &app.diff_search);
    let active_search = app
        .virtual_diff_search_active
        .filter(|(row, _, _)| *row == draw.item_id as usize);
    match line.split_at.filter(|_| !selected) {
        Some(split_at) => {
            // Side-by-side column text is tab-expanded during rendering, so the left
            // column's plain extent is its exact width.
            let left = wide(&line.text[..split_at]);
            let right = wide(&line.text[split_at..]);
            let split_x = text_x + unsafe { tabs.extent(draw.dc, &left) };
            let (right_foreground, right_background) = colors(right_base_style);
            fill_solid(
                draw.dc,
                &Rect {
                    left: split_x,
                    ..draw.item_rect
                },
                right_background,
            );
            if !selected {
                unsafe {
                    paint_virtual_inline_change(
                        draw.dc,
                        &tabs,
                        text_x,
                        draw.item_rect.top,
                        draw.item_rect.bottom,
                        &line.text,
                        line.inline_change,
                        line.style,
                    );
                    paint_virtual_inline_change(
                        draw.dc,
                        &tabs,
                        text_x,
                        draw.item_rect.top,
                        draw.item_rect.bottom,
                        &line.text,
                        line.right_inline_change,
                        line.right_style,
                    );
                }
            }
            unsafe {
                tabs.draw_search_highlights(
                    draw.dc,
                    text_x,
                    draw.item_rect.top,
                    draw.item_rect.bottom,
                    &line.text,
                    &search_ranges,
                    active_search,
                )
            };
            unsafe {
                paint_virtual_text_selection(
                    draw.dc,
                    &tabs,
                    text_x,
                    draw.item_rect.top,
                    draw.item_rect.bottom,
                    &line.text,
                    text_selection,
                )
            };
            unsafe {
                tabs.draw(draw.dc, text_x, draw.item_rect.top, &left);
                SetTextColor(draw.dc, right_foreground);
                tabs.draw(draw.dc, split_x, draw.item_rect.top, &right);
            }
        }
        None => unsafe {
            if !selected {
                paint_virtual_inline_change(
                    draw.dc,
                    &tabs,
                    text_x,
                    draw.item_rect.top,
                    draw.item_rect.bottom,
                    &line.text,
                    line.inline_change,
                    line.style,
                );
            }
            tabs.draw_search_highlights(
                draw.dc,
                text_x,
                draw.item_rect.top,
                draw.item_rect.bottom,
                &line.text,
                &search_ranges,
                active_search,
            );
            paint_virtual_text_selection(
                draw.dc,
                &tabs,
                text_x,
                draw.item_rect.top,
                draw.item_rect.bottom,
                &line.text,
                text_selection,
            );
            tabs.draw(draw.dc, text_x, draw.item_rect.top, &wide(&line.text));
        },
    }
    if !previous.is_null() {
        unsafe { SelectObject(draw.dc, previous) };
    }
    if draw.item_state & ODS_FOCUS != 0 {
        let focus = Rect {
            left: draw.item_rect.left + 1,
            top: draw.item_rect.top + 1,
            right: draw.item_rect.right - 1,
            bottom: draw.item_rect.bottom - 1,
        };
        unsafe { DrawFocusRect(draw.dc, &focus) };
    }

    fn fill_solid(dc: Handle, rect: &Rect, color: u32) {
        let brush = unsafe { CreateSolidBrush(color) };
        if !brush.is_null() {
            unsafe {
                FillRect(dc, rect, brush);
                DeleteObject(brush);
            }
        }
    }
}

/// Foreground and background for an unselected virtual diff row. High contrast uses the
/// system window colors, like the owner-drawn file lists, instead of fixed diff tints.
fn virtual_diff_colors(style: Option<DiffLineStyle>, high_contrast: bool) -> (u32, u32) {
    const COLOR_WINDOW: i32 = 5;
    const COLOR_WINDOWTEXT: i32 = 8;
    if high_contrast {
        return unsafe { (GetSysColor(COLOR_WINDOWTEXT), GetSysColor(COLOR_WINDOW)) };
    }
    style.map_or((0x0000_0000, 0x00ff_ffff), |style| {
        style.colors(high_contrast)
    })
}

unsafe fn paint_virtual_inline_change(
    dc: Handle,
    tabs: &VirtualDiffTabs,
    text_x: i32,
    top: i32,
    bottom: i32,
    text: &str,
    range: Option<(usize, usize)>,
    style: Option<DiffLineStyle>,
) {
    let Some((start, end)) = range.filter(|(start, end)| {
        *start < *end
            && *end <= text.len()
            && text.is_char_boundary(*start)
            && text.is_char_boundary(*end)
    }) else {
        return;
    };
    let Some(style) = style else {
        return;
    };
    let (_, background) = style.colors(unsafe { high_contrast_enabled() });
    let left = wide(&expand_diff_tabs(&text[..start], 1, tabs.tab_size));
    let through = wide(&expand_diff_tabs(&text[..end], 1, tabs.tab_size));
    let mut left_extent = Point { x: 0, y: 0 };
    let mut through_extent = Point { x: 0, y: 0 };
    unsafe {
        GetTextExtentPoint32W(
            dc,
            left.as_ptr(),
            left.len().saturating_sub(1) as i32,
            &mut left_extent,
        );
        GetTextExtentPoint32W(
            dc,
            through.as_ptr(),
            through.len().saturating_sub(1) as i32,
            &mut through_extent,
        );
    }
    let brush = unsafe { CreateSolidBrush(background) };
    if !brush.is_null() {
        unsafe {
            FillRect(
                dc,
                &Rect {
                    left: text_x + left_extent.x,
                    top,
                    right: text_x + through_extent.x,
                    bottom,
                },
                brush,
            );
            DeleteObject(brush);
        }
    }
}

unsafe fn paint_virtual_text_selection(
    dc: Handle,
    tabs: &VirtualDiffTabs,
    text_x: i32,
    top: i32,
    bottom: i32,
    text: &str,
    range: Option<(usize, usize)>,
) {
    let Some((start, end)) = range.filter(|(start, end)| {
        start < end
            && *end <= text.len()
            && text.is_char_boundary(*start)
            && text.is_char_boundary(*end)
    }) else {
        return;
    };
    let prefix = wide(&expand_diff_tabs(&text[..start], 1, tabs.tab_size));
    let through = wide(&expand_diff_tabs(&text[..end], 1, tabs.tab_size));
    let mut start_extent = Point { x: 0, y: 0 };
    let mut end_extent = Point { x: 0, y: 0 };
    unsafe {
        GetTextExtentPoint32W(
            dc,
            prefix.as_ptr(),
            prefix.len().saturating_sub(1) as i32,
            &mut start_extent,
        );
        GetTextExtentPoint32W(
            dc,
            through.as_ptr(),
            through.len().saturating_sub(1) as i32,
            &mut end_extent,
        );
    }
    let (background, alpha_foreground) = unsafe {
        if high_contrast_enabled() {
            (GetSysColor(13), GetSysColor(14))
        } else {
            file_list_selection_colors(GetFocus() != null_mut())
        }
    };
    let _ = alpha_foreground;
    let brush = unsafe { CreateSolidBrush(background) };
    if !brush.is_null() {
        unsafe {
            FillRect(
                dc,
                &Rect {
                    left: text_x + start_extent.x,
                    top,
                    right: text_x + end_extent.x.max(start_extent.x + 1),
                    bottom,
                },
                brush,
            );
            DeleteObject(brush);
        }
    }
}

fn virtual_text_selection_for_row(
    selection: Option<VirtualTextSelection>,
    row_count: usize,
    row: usize,
    text_len: usize,
) -> Option<(usize, usize)> {
    let selection = selection?;
    if row_count == 0 {
        return None;
    }
    let (start, end) = if selection.anchor <= selection.caret {
        (selection.anchor, selection.caret)
    } else {
        (selection.caret, selection.anchor)
    };
    if row < start.row || row > end.row {
        return None;
    }
    let row_start = if row == start.row { start.byte } else { 0 };
    let row_end = if row == end.row { end.byte } else { text_len };
    (row_start.min(text_len) < row_end.min(text_len))
        .then_some((row_start.min(text_len), row_end.min(text_len)))
}

/// Tab stops for virtual diff rows, matching Tcl's diff view: every configured
/// `gui.tabsize` digit widths, offset one column so code after the `+`/`-`/` `
/// prefix aligns as it does in the file.
struct VirtualDiffTabs {
    interval: i32,
    origin: i32,
    tab_size: usize,
}

impl VirtualDiffTabs {
    unsafe fn for_dc(dc: Handle, text_x: i32, tab_size: usize) -> Self {
        let digit = wide("0");
        let mut size = Point { x: 0, y: 0 };
        unsafe { GetTextExtentPoint32W(dc, digit.as_ptr(), 1, &mut size) };
        let width = size.x.max(1);
        Self {
            interval: width * tab_size.max(1) as i32,
            origin: text_x + width,
            tab_size: tab_size.max(1),
        }
    }

    unsafe fn draw(&self, dc: Handle, x: i32, y: i32, text: &[u16]) {
        let tabs = [self.interval];
        unsafe {
            TabbedTextOutW(
                dc,
                x,
                y,
                text.as_ptr(),
                text.len().saturating_sub(1) as i32,
                1,
                tabs.as_ptr(),
                self.origin,
            )
        };
    }

    unsafe fn extent(&self, dc: Handle, text: &[u16]) -> i32 {
        let tabs = [self.interval];
        let extent = unsafe {
            GetTabbedTextExtentW(
                dc,
                text.as_ptr(),
                text.len().saturating_sub(1) as i32,
                1,
                tabs.as_ptr(),
            )
        };
        (extent & 0xffff) as i32
    }

    unsafe fn draw_search_highlights(
        &self,
        dc: Handle,
        x: i32,
        top: i32,
        bottom: i32,
        text: &str,
        ranges: &[std::ops::Range<usize>],
        active: Option<(usize, usize, usize)>,
    ) {
        const MATCH_COLOR: u32 = 0x00cc_eeff;
        const ACTIVE_MATCH_COLOR: u32 = 0x0077_ddff;
        for range in ranges {
            let prefix = expand_diff_tabs(&text[..range.start], 1, self.tab_size);
            let through = expand_diff_tabs(&text[..range.end], 1, self.tab_size);
            let prefix = wide(&prefix);
            let through = wide(&through);
            let mut start_size = Point { x: 0, y: 0 };
            let mut end_size = Point { x: 0, y: 0 };
            unsafe {
                GetTextExtentPoint32W(
                    dc,
                    prefix.as_ptr(),
                    prefix.len().saturating_sub(1) as i32,
                    &mut start_size,
                );
                GetTextExtentPoint32W(
                    dc,
                    through.as_ptr(),
                    through.len().saturating_sub(1) as i32,
                    &mut end_size,
                );
            }
            let start = x + start_size.x;
            let end = x + end_size.x;
            let color = if active.is_some_and(|(_, active_start, active_end)| {
                active_start == range.start && active_end == range.end
            }) {
                ACTIVE_MATCH_COLOR
            } else {
                MATCH_COLOR
            };
            let brush = unsafe { CreateSolidBrush(color) };
            if !brush.is_null() {
                unsafe {
                    FillRect(
                        dc,
                        &Rect {
                            left: start,
                            top,
                            right: end.max(start + 1),
                            bottom,
                        },
                        brush,
                    );
                    DeleteObject(brush);
                }
            }
        }
    }
}

unsafe fn draw_diff_header_button(draw: &DrawItemStruct) {
    const ODS_SELECTED: u32 = 0x0001;
    const ODS_DISABLED: u32 = 0x0004;
    let high_contrast = unsafe { high_contrast_enabled() };
    let disabled = draw.item_state & ODS_DISABLED != 0;
    let pressed = draw.item_state & ODS_SELECTED != 0;
    let checked = draw.control_id as u16 == ID_DIFF_SIDE_BY_SIDE
        && unsafe { SendMessageW(draw.item_window, BM_GETCHECK, 0, 0) } == BST_CHECKED;
    let face_color = if high_contrast {
        unsafe { GetSysColor(15) }
    } else if disabled {
        0x00f2_f2_f2
    } else if pressed || checked {
        0x00e1_e1_e1
    } else {
        0x00fd_fdfd
    };
    let border_color = if high_contrast {
        unsafe { GetSysColor(18) }
    } else {
        0x00bf_bfbf
    };
    let face = unsafe { CreateSolidBrush(face_color) };
    let border = unsafe { CreateSolidBrush(border_color) };
    unsafe {
        FillRect(draw.dc, &draw.item_rect, face);
        FrameRect(draw.dc, &draw.item_rect, border);
        DeleteObject(face);
        DeleteObject(border);
    }
    let font = unsafe { SendMessageW(draw.item_window, WM_GETFONT, 0, 0) } as Handle;
    let previous_font = if font.is_null() {
        null_mut()
    } else {
        unsafe { SelectObject(draw.dc, font) }
    };
    unsafe {
        SetBkMode(draw.dc, 1);
        SetTextColor(
            draw.dc,
            if high_contrast {
                GetSysColor(18)
            } else if disabled {
                0x006d_6d6d
            } else {
                0x0000_0000
            },
        );
    }
    let text = wide(&get_text(draw.item_window));
    let mut text_rect = draw.item_rect;
    unsafe {
        DrawTextW(
            draw.dc,
            text.as_ptr(),
            text.len().saturating_sub(1) as i32,
            &mut text_rect,
            0x0001 | 0x0004 | 0x0020 | 0x0800,
        );
    }
    if !previous_font.is_null() {
        unsafe { SelectObject(draw.dc, previous_font) };
    }
}

fn colored_header_text_rect(control: u16, mut rect: Rect) -> Rect {
    if matches!(control, ID_STAGED_LABEL | ID_UNSTAGED_LABEL) {
        rect.left += 4;
        rect.right = rect.right.max(rect.left + 1);
    }
    rect
}

fn set_multiline_text(window: Handle, text: &str) {
    set_text(window, &normalize_multiline_text(text));
}

struct RedrawGuard<F: FnMut(bool)> {
    set_redraw: F,
}

impl<F: FnMut(bool)> Drop for RedrawGuard<F> {
    fn drop(&mut self) {
        (self.set_redraw)(true);
    }
}

fn with_redraw_suspended<T>(mut set_redraw: impl FnMut(bool), update: impl FnOnce() -> T) -> T {
    set_redraw(false);
    let guard = RedrawGuard { set_redraw };
    let result = update();
    drop(guard);
    result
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

fn diff_display_text(text: &str) -> String {
    diff_display_slice(text).to_owned()
}

fn diff_display_slice(text: &str) -> &str {
    let start = if text.starts_with("@@ ") {
        Some(0)
    } else {
        text.find("\n@@ ").map(|index| index + 1)
    };
    let Some(start) = start else {
        return text;
    };
    &text[start..]
}

fn commit_comment_ranges(message: &str, prefix: &str) -> Vec<(usize, usize)> {
    if prefix.is_empty() {
        return Vec::new();
    }
    let mut offset = 0;
    message
        .split_inclusive('\n')
        .filter_map(|raw_line| {
            let start = offset;
            offset += raw_line.encode_utf16().count();
            let line = raw_line.trim_end_matches(['\n', '\r']);
            line.starts_with(prefix)
                .then(|| (start, start + line.encode_utf16().count()))
        })
        .collect()
}

/// Commit-message comment colour; high contrast uses the theme's disabled-text colour.
fn commit_comment_color(high_contrast: bool) -> u32 {
    const COLOR_GRAYTEXT: i32 = 17;
    if high_contrast {
        unsafe { GetSysColor(COLOR_GRAYTEXT) }
    } else {
        0x0080_8080
    }
}

unsafe fn style_commit_message(app: &App) {
    let text_length = unsafe { GetWindowTextLengthW(app.commit_message) } as usize;
    if text_length == 0 {
        return;
    }
    let mut selection_start = 0i32;
    let mut selection_end = 0i32;
    unsafe {
        SendMessageW(
            app.commit_message,
            EM_GETSEL,
            &mut selection_start as *mut i32 as usize,
            &mut selection_end as *mut i32 as isize,
        );
        SendMessageW(app.commit_message, EM_SETSEL, 0, text_length as isize);
    }
    let mut normal = CharFormat2W::for_color(0, 0, false);
    normal.effects |= CFE_AUTOCOLOR;
    unsafe {
        SendMessageW(
            app.commit_message,
            EM_SETCHARFORMAT,
            SCF_SELECTION,
            &normal as *const CharFormat2W as isize,
        );
    }
    let comment = CharFormat2W::for_color(
        commit_comment_color(unsafe { high_contrast_enabled() }),
        0,
        false,
    );
    for (start, end) in commit_comment_ranges(&get_text(app.commit_message), &app.comment_prefix) {
        unsafe {
            SendMessageW(app.commit_message, EM_SETSEL, start, end as isize);
            SendMessageW(
                app.commit_message,
                EM_SETCHARFORMAT,
                SCF_SELECTION,
                &comment as *const CharFormat2W as isize,
            );
        }
    }
    unsafe {
        SendMessageW(
            app.commit_message,
            EM_SETSEL,
            selection_start.max(0) as usize,
            selection_end.max(selection_start) as isize,
        );
    }
}

fn unified_diff_render(text: &str) -> DiffRender {
    let text = diff_display_text(text);
    let mut offset = 0usize;
    let lines = text
        .split_inclusive('\n')
        .map(|raw_line| {
            let start = offset;
            offset += raw_line.encode_utf16().count();
            let line = raw_line
                .strip_suffix('\n')
                .unwrap_or(raw_line)
                .strip_suffix('\r')
                .unwrap_or(raw_line);
            (start, line)
        })
        .collect::<Vec<_>>();
    let mut formats = Vec::new();
    let mut removals = Vec::new();
    let mut additions = Vec::new();
    let mut in_hunk = false;
    let flush_changes = |formats: &mut Vec<(usize, usize, DiffLineStyle)>,
                         removals: &mut Vec<(usize, &str)>,
                         additions: &mut Vec<(usize, &str)>| {
        let mut used = vec![false; additions.len()];
        let large = removals.len() > 256 || additions.len() > 256;
        for (removal_index, (left_offset, left)) in removals.drain(..).enumerate() {
            let pair = if large {
                (removal_index < additions.len()).then_some(removal_index)
            } else {
                additions
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| !used[*index])
                    .map(|(index, (_, right))| (index, diff_line_similarity(left, right)))
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .filter(|(_, score)| *score >= 0.2)
                    .map(|(index, _)| index)
            };
            if let Some(index) = pair {
                let (right_offset, right) = additions[index];
                let (left_range, right_range) = inline_changed_ranges(left, right);
                used[index] = true;
                if !left_range.is_empty() {
                    formats.push((
                        left_offset + 1 + chars_to_utf16(left, left_range.start),
                        left_offset + 1 + chars_to_utf16(left, left_range.end),
                        DiffLineStyle::Removal,
                    ));
                }
                if !right_range.is_empty() {
                    formats.push((
                        right_offset + 1 + chars_to_utf16(right, right_range.start),
                        right_offset + 1 + chars_to_utf16(right, right_range.end),
                        DiffLineStyle::Addition,
                    ));
                }
            } else {
                formats.push((
                    left_offset + 1,
                    left_offset + 1 + left.encode_utf16().count(),
                    DiffLineStyle::Removal,
                ));
            }
        }
        for (index, (offset, line)) in additions.drain(..).enumerate() {
            if !used[index] {
                formats.push((
                    offset + 1,
                    offset + 1 + line.encode_utf16().count(),
                    DiffLineStyle::Addition,
                ));
            }
        }
    };
    for (start, line) in lines {
        if line.starts_with("@@ ") {
            flush_changes(&mut formats, &mut removals, &mut additions);
            in_hunk = true;
            formats.push((
                start,
                start + line.encode_utf16().count(),
                DiffLineStyle::Hunk,
            ));
        } else if in_hunk && line.starts_with('-') && !line.starts_with("--- ") {
            removals.push((start, &line[1..]));
        } else if in_hunk && line.starts_with('+') && !line.starts_with("+++ ") {
            additions.push((start, &line[1..]));
        } else {
            flush_changes(&mut formats, &mut removals, &mut additions);
        }
    }
    flush_changes(&mut formats, &mut removals, &mut additions);
    DiffRender {
        utf16_len: offset,
        lines: text
            .lines()
            .enumerate()
            .map(|(index, _)| DiffDisplayLine {
                old_source_line: Some(index),
                new_source_line: Some(index),
                split_at: None,
            })
            .collect(),
        formats,
        text,
    }
}

fn set_diff_message(app: &mut App, text: &str) {
    app.diff_source.clear();
    app.full_diff_source.clear();
    app.virtual_diff_restore = None;
    app.diff_display_lines.clear();
    app.diff_gutter_lines.clear();
    app.virtual_diff_active = false;
    app.virtual_diff_lines.clear();
    app.virtual_diff_text_selection = None;
    app.virtual_diff_pending_mouse = None;
    app.virtual_diff_drag_point = None;
    app.virtual_diff_last_double_click = None;
    unsafe {
        SendMessageW(app.virtual_diff, LB_SETCOUNT, 0, 0);
        ShowWindow(app.virtual_diff, 0);
        ShowWindow(app.diff_view, SW_SHOW);
        ShowWindow(control_by_id(app, ID_DIFF_GUTTER), SW_SHOW);
    }
    set_text(app.diff_view, text);
    replace_stale_large_diff_status(app, text);
}

fn is_large_diff_loaded_status(text: &str) -> bool {
    text.starts_with("Large diff loaded with ")
}

fn replace_stale_large_diff_status(app: &App, replacement: &str) {
    if is_large_diff_loaded_status(&get_text(app.status_text)) {
        set_text(app.status_text, replacement);
    }
}

fn should_use_virtual_diff(renderer: DiffRenderer, side_by_side: bool, text_len: usize) -> bool {
    renderer == DiffRenderer::Virtual
        || (renderer == DiffRenderer::Auto && !side_by_side && text_len > 256 * 1024)
}

fn should_use_virtual_formatted_diff(
    renderer: DiffRenderer,
    format_count: usize,
    rtf_streaming: bool,
) -> bool {
    renderer != DiffRenderer::Rtf && format_count > if rtf_streaming { 4096 } else { 1024 }
}

fn virtual_diff_row_height(diff_line_height: i32) -> i32 {
    diff_line_height.max(18)
}

/// Width reserved for the `old new` line-number gutter of unified virtual rows. The
/// label is drawn 5 px in, so larger diff fonts widen the gutter instead of overlapping
/// the `+`/`-` prefix.
fn virtual_diff_gutter_width(dpi: u32, label_width: i32) -> i32 {
    dpi_scale(105, dpi).max(label_width + dpi_scale(15, dpi))
}

/// Gutter width for the font currently selected into `dc`.
unsafe fn virtual_diff_gutter_width_for_dc(dc: Handle, dpi: u32) -> i32 {
    let label = wide("00000 00000");
    let mut size = Point { x: 0, y: 0 };
    unsafe {
        GetTextExtentPoint32W(
            dc,
            label.as_ptr(),
            label.len().saturating_sub(1) as i32,
            &mut size,
        )
    };
    virtual_diff_gutter_width(dpi, size.x)
}

unsafe fn set_virtual_diff_text(app: &mut App, source: &str) {
    app.full_diff_source = source.to_owned();
    app.diff_source = source.to_owned();
    app.virtual_diff_lines = virtual_unified_diff_lines(source);
    unsafe { activate_virtual_diff(app) };
}

fn virtual_unified_diff_lines(source: &str) -> Vec<VirtualDiffLine> {
    let display = diff_display_slice(source);
    let source_line_offset = source
        .lines()
        .position(|line| line.starts_with("@@ "))
        .unwrap_or(0);
    let mut lines = Vec::with_capacity(display.lines().count());
    let mut old_line = None;
    let mut new_line = None;
    for (index, text) in display.lines().enumerate() {
        let (style, gutter) = if text.starts_with("@@ ") {
            let body = text.split_whitespace().collect::<Vec<_>>();
            old_line = body
                .get(1)
                .and_then(|value| value.trim_start_matches('-').split(',').next())
                .and_then(|value| value.parse::<usize>().ok());
            new_line = body
                .get(2)
                .and_then(|value| value.trim_start_matches('+').split(',').next())
                .and_then(|value| value.parse::<usize>().ok());
            (Some(DiffLineStyle::Hunk), String::new())
        } else if let (Some(old), Some(new)) = (old_line, new_line) {
            if text.starts_with('+') && !text.starts_with("+++ ") {
                new_line = Some(new + 1);
                (Some(DiffLineStyle::Addition), format!("      {new:>5}"))
            } else if text.starts_with('-') && !text.starts_with("--- ") {
                old_line = Some(old + 1);
                (Some(DiffLineStyle::Removal), format!("{old:>5}      "))
            } else if text.is_empty() || text.starts_with(' ') {
                old_line = Some(old + 1);
                new_line = Some(new + 1);
                (None, format!("{old:>5} {new:>5}"))
            } else {
                (None, String::new())
            }
        } else if text.starts_with('+') && !text.starts_with("+++ ") {
            (Some(DiffLineStyle::Addition), String::new())
        } else if text.starts_with('-') && !text.starts_with("--- ") {
            (Some(DiffLineStyle::Removal), String::new())
        } else {
            (None, String::new())
        };
        lines.push(VirtualDiffLine {
            text: text.to_owned(),
            gutter,
            style,
            right_style: None,
            inline_change: None,
            right_inline_change: None,
            split_at: None,
            old_source_line: Some(source_line_offset + index),
            new_source_line: Some(source_line_offset + index),
        });
    }
    apply_virtual_unified_inline_changes(&mut lines);
    lines
}

fn apply_virtual_unified_inline_changes(lines: &mut [VirtualDiffLine]) {
    let mut block = 0;
    while block < lines.len() {
        let start = block;
        while block < lines.len()
            && matches!(
                lines[block].style,
                Some(DiffLineStyle::Addition | DiffLineStyle::Removal)
            )
        {
            block += 1;
        }
        if block == start {
            block += 1;
            continue;
        }
        let removals = (start..block)
            .filter(|index| lines[*index].style == Some(DiffLineStyle::Removal))
            .collect::<Vec<_>>();
        let additions = (start..block)
            .filter(|index| lines[*index].style == Some(DiffLineStyle::Addition))
            .collect::<Vec<_>>();
        let large = removals.len() > 256 || additions.len() > 256;
        let mut used = vec![false; additions.len()];
        for (removal_position, removal) in removals.into_iter().enumerate() {
            let left = lines[removal]
                .text
                .strip_prefix('-')
                .unwrap_or(&lines[removal].text);
            let addition = if large {
                (removal_position < additions.len()).then_some(removal_position)
            } else {
                additions
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| !used[*index])
                    .map(|(index, addition)| {
                        let right = lines[*addition]
                            .text
                            .strip_prefix('+')
                            .unwrap_or(&lines[*addition].text);
                        (index, diff_line_similarity(left, right))
                    })
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .filter(|(_, score)| *score >= 0.2)
                    .map(|(index, _)| index)
            };
            let Some(addition_position) = addition else {
                continue;
            };
            used[addition_position] = true;
            let addition = additions[addition_position];
            let right = lines[addition]
                .text
                .strip_prefix('+')
                .unwrap_or(&lines[addition].text);
            let (left_range, right_range) = inline_changed_ranges(left, right);
            lines[removal].inline_change = char_range_to_byte_range(left, left_range, usize::MAX)
                .map(|(start, end)| (start + 1, end + 1));
            lines[addition].inline_change =
                char_range_to_byte_range(right, right_range, usize::MAX)
                    .map(|(start, end)| (start + 1, end + 1));
        }
    }
}

fn side_by_side_virtual_lines(source: &str, render: &DiffRender) -> Vec<VirtualDiffLine> {
    let source_lines = source.lines().collect::<Vec<_>>();
    let display_offset = source_lines
        .iter()
        .position(|line| line.starts_with("@@ "))
        .unwrap_or(0);
    let lines = render
        .text
        .lines()
        .zip(&render.lines)
        .map(|(text, display_line)| {
            let old_source_line = display_line
                .old_source_line
                .map(|line| display_offset + line);
            let new_source_line = display_line
                .new_source_line
                .map(|line| display_offset + line);
            let old_style = old_source_line.and_then(|index| {
                source_lines.get(index).and_then(|line| {
                    (line.starts_with('-') && !line.starts_with("--- "))
                        .then_some(DiffLineStyle::Removal)
                })
            });
            let new_style = new_source_line.and_then(|index| {
                source_lines.get(index).and_then(|line| {
                    (line.starts_with('+') && !line.starts_with("+++ "))
                        .then_some(DiffLineStyle::Addition)
                })
            });
            VirtualDiffLine {
                text: text.to_owned(),
                gutter: String::new(),
                style: text
                    .starts_with("@@ ")
                    .then_some(DiffLineStyle::Hunk)
                    .or(old_style),
                right_style: new_style,
                inline_change: None,
                right_inline_change: None,
                split_at: display_line.split_at,
                old_source_line,
                new_source_line,
            }
        })
        .collect::<Vec<_>>();
    lines
}

unsafe fn set_virtual_side_by_side_diff_text(app: &mut App, source: &str, render: &DiffRender) {
    app.full_diff_source = source.to_owned();
    app.diff_source = source.to_owned();
    app.virtual_diff_lines = side_by_side_virtual_lines(source, render);
    unsafe { activate_virtual_diff(app) };
}

unsafe fn activate_virtual_diff(app: &mut App) {
    // Virtual-mode commands read `virtual_diff_lines` directly. Keeping a second
    // metadata vector here duplicated the full row model for no UI benefit.
    app.diff_display_lines.clear();
    app.diff_gutter_lines.clear();
    app.virtual_diff_active = true;
    app.virtual_diff_search_active = None;
    app.virtual_diff_text_selection = None;
    app.virtual_diff_pending_mouse = None;
    app.virtual_diff_drag_point = None;
    app.virtual_diff_last_double_click = None;
    set_text(app.virtual_diff, "Diff rows");
    unsafe { hide_diff_hunk_tooltip(app) };
    let longest = app
        .virtual_diff_lines
        .iter()
        .max_by_key(|line| diff_tab_columns(&line.text, 1, app.diff_tab_size))
        .map(|line| expand_diff_tabs(&line.text, 1, app.diff_tab_size))
        .unwrap_or_default();
    let longest_width = app.fonts.as_ref().map_or(1, |fonts| unsafe {
        measure_text_width(app.virtual_diff, fonts.diff, &longest)
    });
    let gutter_label_width = app.fonts.as_ref().map_or(0, |fonts| unsafe {
        measure_text_width(app.virtual_diff, fonts.diff, "00000 00000")
    });
    let line_height = app.fonts.as_ref().map_or(20, |fonts| {
        virtual_diff_row_height(fonts.diff_line) as usize
    });
    unsafe {
        SendMessageW(app.virtual_diff, LB_SETITEMHEIGHT, 0, line_height as isize);
        SendMessageW(
            app.virtual_diff,
            LB_SETCOUNT,
            app.virtual_diff_lines.len(),
            0,
        );
        SendMessageW(
            app.virtual_diff,
            LB_SETHORIZONTALEXTENT,
            (longest_width
                + virtual_diff_gutter_width(GetDpiForWindow(app.virtual_diff), gutter_label_width)
                + 15)
                .max(1) as usize,
            0,
        );
        SendMessageW(app.virtual_diff, LB_SETCURSEL, 0, 0);
        if let Some((top, current, selected)) = app.virtual_diff_restore.take() {
            SendMessageW(app.virtual_diff, LB_SETSEL, 0, -1);
            for row in selected {
                SendMessageW(app.virtual_diff, LB_SETSEL, 1, row as isize);
            }
            SendMessageW(app.virtual_diff, LB_SETCURSEL, current, 0);
            SendMessageW(app.virtual_diff, 0x0197, top, 0);
        }
        relayout(app);
        InvalidateRect(control_by_id(app, ID_DIFF_MAP), null(), 1);
    }
    set_text(
        app.status_text,
        &format!(
            "Large diff loaded with {} virtual rows. Select rows for copy or partial staging.",
            app.virtual_diff_lines.len()
        ),
    );
}

fn should_style_large_diff_range(format_count: usize, style: DiffLineStyle) -> bool {
    let limit = 1024;
    format_count <= limit || matches!(style, DiffLineStyle::Hunk)
}

fn rtf_streaming_enabled(renderer: DiffRenderer, format_count: usize) -> bool {
    if renderer == DiffRenderer::Rtf {
        return true;
    }
    if renderer == DiffRenderer::Virtual {
        return false;
    }
    match std::env::var("GIT_GUI_RUST_STREAM_RTF").ok().as_deref() {
        Some("0" | "false") => false,
        Some("1" | "true") => true,
        _ => format_count >= 64,
    }
}

fn append_rtf_style(output: &mut Vec<u8>, style: Option<DiffLineStyle>, base_effects: u32) {
    output.extend_from_slice(b"\\f0");
    output.extend_from_slice(
        if style == Some(DiffLineStyle::Hunk) || base_effects & CFE_BOLD != 0 {
            b"\\b"
        } else {
            b"\\b0"
        },
    );
    output.extend_from_slice(if base_effects & CFE_ITALIC != 0 {
        b"\\i"
    } else {
        b"\\i0"
    });
    output.extend_from_slice(match style {
        Some(DiffLineStyle::Hunk) => b"\\cf1\\highlight4 ",
        Some(DiffLineStyle::Addition) => b"\\cf2\\highlight5 ",
        Some(DiffLineStyle::Removal) => b"\\cf3\\highlight6 ",
        None => b"\\cf0\\highlight0 ",
    });
}

/// Builds the RTF color table from `DiffLineStyle::colors`: entries 1-3 are the hunk,
/// addition, and removal foregrounds and 4-6 their backgrounds; 0 is the automatic color.
fn append_rtf_color_table(output: &mut Vec<u8>, high_contrast: bool) {
    output.extend_from_slice(b"{\\colortbl;");
    let foregrounds = DiffLineStyle::ALL.map(|style| style.colors(high_contrast).0);
    let backgrounds = DiffLineStyle::ALL.map(|style| style.colors(high_contrast).1);
    for color in foregrounds.into_iter().chain(backgrounds) {
        output.extend_from_slice(
            format!(
                "\\red{}\\green{}\\blue{};",
                color & 0xff,
                (color >> 8) & 0xff,
                (color >> 16) & 0xff
            )
            .as_bytes(),
        );
    }
    output.push(b'}');
}

fn append_rtf_text(output: &mut Vec<u8>, text: &str) {
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\\' => output.extend_from_slice(br"\\"),
            '{' => output.extend_from_slice(br"\{"),
            '}' => output.extend_from_slice(br"\}"),
            '\r' => {
                if characters.peek() == Some(&'\n') {
                    characters.next();
                }
                output.extend_from_slice(b"\\par\r\n");
            }
            '\n' => output.extend_from_slice(b"\\par\r\n"),
            '\t' => output.extend_from_slice(b"\\tab "),
            character if character.is_ascii_graphic() || character == ' ' => {
                output.push(character as u8)
            }
            character => {
                let mut units = [0u16; 2];
                let units = character.encode_utf16(&mut units);
                for unit in units {
                    let signed = i16::from_ne_bytes(unit.to_ne_bytes());
                    output.extend_from_slice(format!("\\u{signed}?").as_bytes());
                }
            }
        }
    }
}

fn diff_render_rtf(
    render: &DiffRender,
    font_name: &str,
    font_size_half_points: i32,
    base_effects: u32,
    high_contrast: bool,
) -> Result<Vec<u8>, &'static str> {
    let mut ranges = render
        .formats
        .iter()
        .copied()
        .filter(|(start, end, _)| start < end)
        .collect::<Vec<_>>();
    ranges.sort_by_key(|(start, end, _)| (*start, *end));
    for pair in ranges.windows(2) {
        if pair[0].1 > pair[1].0 {
            return Err("overlapping Rich Edit format ranges");
        }
    }

    let mut output = Vec::with_capacity(render.text.len() + ranges.len() * 24 + 512);
    output.extend_from_slice(b"{\\rtf1\\ansi\\deff0{\\fonttbl{\\f0\\fnil\\fcharset0 ");
    append_rtf_text(&mut output, font_name);
    output.extend_from_slice(b";}}");
    append_rtf_color_table(&mut output, high_contrast);
    output
        .extend_from_slice(format!("\\viewkind4\\uc1\\f0\\fs{font_size_half_points} ").as_bytes());

    let mut range_index = 0;
    let mut run = String::new();
    let mut run_style = None;
    let mut utf16_offset = 0usize;
    for character in render.text.chars() {
        while ranges
            .get(range_index)
            .is_some_and(|(_, end, _)| *end <= utf16_offset)
        {
            range_index += 1;
        }
        let style = ranges.get(range_index).and_then(|(start, end, style)| {
            (*start <= utf16_offset && utf16_offset < *end).then_some(*style)
        });
        if style != run_style {
            if !run.is_empty() {
                append_rtf_style(&mut output, run_style, base_effects);
                append_rtf_text(&mut output, &run);
                run.clear();
            }
            run_style = style;
        }
        run.push(character);
        utf16_offset += character.len_utf16();
    }
    if !run.is_empty() {
        append_rtf_style(&mut output, run_style, base_effects);
        append_rtf_text(&mut output, &run);
    }
    if ranges.last().is_some_and(|(_, end, _)| *end > utf16_offset) {
        return Err("Rich Edit format range exceeds rendered text");
    }
    output.extend_from_slice(b"}");
    Ok(output)
}

unsafe fn stream_diff_rtf(window: Handle, render: &DiffRender) -> Result<usize, String> {
    let (font_name, font_size, base_effects) = unsafe { CharFormat2W::rich_edit_rtf_font(window) };
    let high_contrast = unsafe { high_contrast_enabled() };
    let generated = diff_render_rtf(render, &font_name, font_size, base_effects, high_contrast)
        .map_err(str::to_owned)?;
    let data = generated.as_slice();
    let mut state = RtfStreamState { data, offset: 0 };
    let mut stream = EditStreamW {
        cookie: &mut state as *mut _ as usize,
        error: 0,
        callback: Some(stream_rtf_chunk),
    };
    unsafe {
        SendMessageW(window, EM_SETSEL, 0, -1);
        SendMessageW(
            window,
            EM_STREAMIN,
            SF_RTF | SFF_SELECTION,
            &mut stream as *mut _ as isize,
        );
        SendMessageW(window, EM_SETSEL, 0, 0);
    }
    if stream.error != 0 {
        return Err(format!("Rich Edit RTF stream error {}", stream.error));
    }
    if state.offset != data.len() {
        return Err(format!(
            "Rich Edit consumed {} of {} RTF bytes",
            state.offset,
            data.len()
        ));
    }
    Ok(data.len())
}

unsafe fn set_diff_text(app: &mut App, text: &str) {
    app.full_diff_source = text.to_owned();
    if should_use_virtual_diff(app.diff_renderer, app.diff_side_by_side, text.len()) {
        if app.diff_side_by_side && !diff_is_binary(text) {
            app.diff_source = diff_display_text(text);
            app.virtual_diff_lines =
                side_by_side_virtual_lines_direct(text, &app.diff_source, app.diff_tab_size);
            unsafe { activate_virtual_diff(app) };
            return;
        }
        unsafe { set_virtual_diff_text(app, text) };
        return;
    }
    replace_stale_large_diff_status(app, "Diff loaded.");
    app.virtual_diff_restore = None;
    app.virtual_diff_active = false;
    app.virtual_diff_lines.clear();
    unsafe {
        SendMessageW(app.virtual_diff, LB_SETCOUNT, 0, 0);
        relayout(app);
    }
    app.diff_source = diff_display_text(text);
    let format_limit = if rtf_streaming_enabled(app.diff_renderer, usize::MAX) {
        4096
    } else {
        1024
    };
    if app.diff_renderer == DiffRenderer::Auto
        && app.diff_side_by_side
        && !diff_is_binary(&app.diff_source)
        && guaranteed_side_by_side_virtual(&app.diff_source, format_limit)
    {
        app.virtual_diff_lines =
            side_by_side_virtual_lines_direct(text, &app.diff_source, app.diff_tab_size);
        unsafe { activate_virtual_diff(app) };
        return;
    }
    let render = if app.diff_side_by_side && !diff_is_binary(&app.diff_source) {
        side_by_side_diff_render_with_tab_size(&app.diff_source, app.diff_tab_size)
    } else {
        unified_diff_render(&app.diff_source)
    };
    let format_count = render.formats.len();
    let rtf_requested = rtf_streaming_enabled(app.diff_renderer, format_count);
    if should_use_virtual_formatted_diff(app.diff_renderer, format_count, rtf_requested) {
        if app.diff_side_by_side {
            unsafe { set_virtual_side_by_side_diff_text(app, text, &render) };
        } else {
            unsafe { set_virtual_diff_text(app, text) };
        }
        return;
    }
    let text = normalize_multiline_text(&render.text);
    let diff_view = app.diff_view;
    let rtf_result = rtf_requested.then(|| {
        with_redraw_suspended(
            |enabled| unsafe {
                SendMessageW(diff_view, WM_SETREDRAW, usize::from(enabled), 0);
                if enabled {
                    InvalidateRect(diff_view, null(), 1);
                    UpdateWindow(diff_view);
                }
            },
            || unsafe { stream_diff_rtf(diff_view, &render) },
        )
    });
    match rtf_result {
        Some(Ok(_bytes)) => {
            app.diff_display_lines = render.lines;
            app.diff_gutter_lines = if app.diff_side_by_side {
                vec![String::new(); app.diff_display_lines.len()]
            } else {
                diff_line_numbers(&text)
            };
            let parent = unsafe { GetParent(app.diff_view) };
            unsafe { InvalidateRect(GetDlgItem(parent, i32::from(ID_DIFF_MAP)), null(), 1) };
            return;
        }
        Some(Err(error)) => {
            eprintln!("{error}; falling back to Rich Edit character formatting");
        }
        None => {}
    }
    with_redraw_suspended(
        |enabled| unsafe {
            SendMessageW(diff_view, WM_SETREDRAW, usize::from(enabled), 0);
            if enabled {
                InvalidateRect(diff_view, null(), 1);
                UpdateWindow(diff_view);
            }
        },
        || {
            set_text(app.diff_view, &text);
            for (start, end, style) in render.formats {
                if !should_style_large_diff_range(format_count, style) {
                    continue;
                }
                if start == end {
                    continue;
                }
                let (color, background) = style.colors(unsafe { high_contrast_enabled() });
                let format =
                    CharFormat2W::for_color(color, background, style == DiffLineStyle::Hunk);
                unsafe {
                    SendMessageW(app.diff_view, EM_SETSEL, start, end as isize);
                    SendMessageW(
                        app.diff_view,
                        EM_SETCHARFORMAT,
                        SCF_SELECTION,
                        &format as *const CharFormat2W as isize,
                    );
                }
            }
            app.diff_display_lines = render.lines;
            app.diff_gutter_lines = if app.diff_side_by_side {
                vec![String::new(); app.diff_display_lines.len()]
            } else {
                diff_line_numbers(&text)
            };
            unsafe { SendMessageW(app.diff_view, EM_SETSEL, 0, 0) };
        },
    );
    let parent = unsafe { GetParent(app.diff_view) };
    unsafe {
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

fn nearest_diff_map_position(
    positions: &[usize],
    line_count: usize,
    y: usize,
    height: usize,
) -> Option<usize> {
    let target = y.saturating_mul(line_count.max(1)) / height.max(1);
    positions
        .iter()
        .copied()
        .min_by_key(|line| line.abs_diff(target))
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
    let high_contrast = unsafe { high_contrast_enabled() };
    let background = if high_contrast {
        unsafe { GetSysColorBrush(15) }
    } else {
        unsafe { CreateSolidBrush(0x00f0_f0_f0) }
    };
    unsafe { FillRect(dc, &rect, background) };
    if !high_contrast && !background.is_null() {
        unsafe { DeleteObject(background) };
    }
    let (line_count, positions) = if app.virtual_diff_active {
        (
            app.virtual_diff_lines.len().max(1),
            app.virtual_diff_lines
                .iter()
                .enumerate()
                .filter(|(_, line)| line.style == Some(DiffLineStyle::Hunk))
                .map(|(index, _)| index)
                .collect::<Vec<_>>(),
        )
    } else {
        let text = get_text(app.diff_view);
        (text.lines().count().max(1), diff_change_positions(&text))
    };
    let marker = if high_contrast {
        unsafe { GetSysColorBrush(13) }
    } else {
        unsafe { CreateSolidBrush(0x0000_8bd1) }
    };
    for line in positions {
        let y = rect.top + (line * (rect.bottom - rect.top).max(1) as usize / line_count) as i32;
        let item = Rect {
            left: rect.left + 1,
            top: y,
            right: rect.right - 1,
            bottom: (y + 4).min(rect.bottom),
        };
        unsafe { FillRect(dc, &item, marker) };
    }
    if !high_contrast && !marker.is_null() {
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
    let height = (rect.bottom - rect.top).max(1);
    let target = y.clamp(0, height.saturating_sub(1)) as usize;
    let (line_count, positions) = if app.virtual_diff_active {
        (
            app.virtual_diff_lines.len().max(1),
            app.virtual_diff_lines
                .iter()
                .enumerate()
                .filter(|(_, line)| line.style == Some(DiffLineStyle::Hunk))
                .map(|(index, _)| index)
                .collect::<Vec<_>>(),
        )
    } else {
        let text = get_text(app.diff_view);
        (text.lines().count().max(1), diff_change_positions(&text))
    };
    let Some(line) = nearest_diff_map_position(&positions, line_count, target, height as usize)
    else {
        return false;
    };
    if app.virtual_diff_active {
        unsafe {
            SendMessageW(app.virtual_diff, LB_SETSEL, 0, -1);
            SendMessageW(app.virtual_diff, LB_SETCURSEL, line, 0);
            SendMessageW(app.virtual_diff, LB_SETSEL, 1, line as isize);
            SendMessageW(app.virtual_diff, 0x0197, line.saturating_sub(2), 0);
        }
        return true;
    }
    const EM_LINEINDEX: u32 = 0x00bb;
    let caret = unsafe { SendMessageW(app.diff_view, EM_LINEINDEX, line, 0) };
    unsafe { SendMessageW(app.diff_view, EM_SETSEL, caret as usize, caret) };
    true
}

/// Builds one gutter label per diff line like Tcl's `ui_diff_ln`: `old new` for context,
/// one side for removals and additions, and blank for hunk headers and other lines.
fn diff_line_numbers(text: &str) -> Vec<String> {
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
                output.push(format!("      {new_number:>5}"));
                new = Some(new_number + 1);
            } else if line.starts_with('-') {
                output.push(format!("{old_number:>5}      "));
                old = Some(old_number + 1);
            } else if line.is_empty() || line.starts_with(' ') {
                output.push(format!("{old_number:>5} {new_number:>5}"));
                old = Some(old_number + 1);
                new = Some(new_number + 1);
            } else {
                // `\ No newline at end of file` and anything else is not a file line.
                output.push(String::new());
            }
        } else {
            output.push(String::new());
        }
    }
    output
}

/// Paints each visible diff line's label at that line's pixel position in the diff view,
/// so the numbers stay aligned through fonts, bold hunk headers and partial-line scrolling.
unsafe fn draw_diff_gutter(app: &App, draw: &DrawItemStruct) {
    const EM_LINEINDEX: u32 = 0x00bb;
    const EM_POSFROMCHAR: u32 = 0x00d6;
    let rect = draw.item_rect;
    let high_contrast = unsafe { high_contrast_enabled() };
    let brush = if high_contrast {
        unsafe { GetSysColorBrush(15) }
    } else {
        unsafe { CreateSolidBrush(0x00f0_f0f0) }
    };
    if !brush.is_null() {
        unsafe { FillRect(draw.dc, &rect, brush) };
        if !high_contrast {
            unsafe { DeleteObject(brush) };
        }
    }
    if app.diff_gutter_lines.iter().all(String::is_empty) {
        return;
    }
    let mut font = app.fonts.as_ref().map_or(null_mut(), |fonts| fonts.diff);
    if font.is_null() {
        font = unsafe { SendMessageW(app.diff_view, WM_GETFONT, 0, 0) } as Handle;
    }
    let previous_font = if font.is_null() {
        null_mut()
    } else {
        unsafe { SelectObject(draw.dc, font) }
    };
    unsafe {
        SetBkMode(draw.dc, 1);
        SetTextColor(
            draw.dc,
            if high_contrast {
                GetSysColor(17)
            } else {
                0x0088_8888
            },
        );
    }
    let first = unsafe { SendMessageW(app.diff_view, EM_GETFIRSTVISIBLELINE, 0, 0) }.max(0);
    // Stop at the diff's text area so no number sits beside its horizontal scroll bar.
    let mut client = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut text_bottom = Point { x: 0, y: 0 };
    unsafe {
        GetClientRect(app.diff_view, &mut client);
        text_bottom.y = client.bottom;
        ClientToScreen(app.diff_view, &mut text_bottom);
        ScreenToClient(draw.item_window, &mut text_bottom);
    }
    let bottom = text_bottom.y.min(rect.bottom);
    for (line, label) in app
        .diff_gutter_lines
        .iter()
        .enumerate()
        .skip(first as usize)
    {
        let index = unsafe { SendMessageW(app.diff_view, EM_LINEINDEX, line, 0) };
        if index < 0 {
            break;
        }
        let mut point = Point { x: 0, y: 0 };
        unsafe {
            SendMessageW(
                app.diff_view,
                EM_POSFROMCHAR,
                &mut point as *mut Point as usize,
                index,
            );
            ClientToScreen(app.diff_view, &mut point);
            ScreenToClient(draw.item_window, &mut point);
        }
        if point.y >= bottom {
            break;
        }
        if label.is_empty() {
            continue;
        }
        let text: Vec<u16> = label.encode_utf16().collect();
        let mut label_rect = Rect {
            left: rect.left + DIFF_GUTTER_PADDING,
            top: point.y,
            right: rect.right,
            bottom,
        };
        unsafe {
            DrawTextW(
                draw.dc,
                text.as_ptr(),
                text.len() as i32,
                &mut label_rect,
                0x0020 | 0x0800,
            );
        }
    }
    if !previous_font.is_null() {
        unsafe { SelectObject(draw.dc, previous_font) };
    }
}

/// Tcl's `ui_diff_ln` is 11 diff-font characters wide with 4 pixels of padding per side.
const DIFF_GUTTER_COLUMNS: i32 = 11;
const DIFF_GUTTER_PADDING: i32 = 4;

/// Resizes the gutter to `DIFF_GUTTER_COLUMNS` diff-font characters (at most a third of
/// the diff pane) and gives the rest of the pane to the change map and diff view.
fn fit_diff_gutter(rects: &mut [(u16, LayoutRect)], character_width: i32, show_map: bool) {
    let find =
        |rects: &[(u16, LayoutRect)], id| rects.iter().position(|(rect_id, _)| *rect_id == id);
    let (Some(gutter), Some(map), Some(diff)) = (
        find(rects, ID_DIFF_GUTTER),
        find(rects, ID_DIFF_MAP),
        find(rects, ID_DIFF),
    ) else {
        return;
    };
    let left = rects[gutter].1.x;
    let pane_right = rects[map].1.x + rects[map].1.width;
    let pane_width = pane_right - left;
    let map_width = if show_map { rects[map].1.width } else { 0 };
    let width = (character_width.max(1) * DIFF_GUTTER_COLUMNS + DIFF_GUTTER_PADDING * 2)
        .min((pane_width - map_width) / 3)
        .max(1);
    rects[gutter].1.width = width;
    rects[map].1.x = pane_right - rects[map].1.width;
    rects[diff].1.x = left + width;
    rects[diff].1.width = (pane_width - width - map_width).max(1);
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

unsafe fn create_gui_font(window: Handle, font: &GuiFont) -> Handle {
    unsafe { create_gui_font_with_underline(window, font, false) }
}

unsafe fn create_gui_font_with_underline(
    window: Handle,
    font: &GuiFont,
    underline: bool,
) -> Handle {
    let _ = window;
    let height = gui_font_height(font.size);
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
            u32::from(underline),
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

fn active_commit_message_label(
    amend: bool,
    merge: bool,
    no_commits: bool,
    metadata: Option<&LastCommitMetadata>,
) -> String {
    let mut label = if amend {
        if metadata.is_some_and(|metadata| metadata.parent_count == 0) {
            "Amended Initial Commit Message:"
        } else if metadata.is_some_and(|metadata| metadata.parent_count > 1) {
            "Amended Merge Commit Message:"
        } else {
            "Amended Commit Message:"
        }
    } else if merge {
        "Merge Commit Message:"
    } else if no_commits {
        "Initial Commit Message:"
    } else {
        commit_message_label()
    }
    .to_owned();
    if amend && let Some(metadata) = metadata {
        label.push_str(&format!(
            "   Author: {}   Date: {}",
            metadata.author, metadata.author_date
        ));
    }
    label
}

fn stage_changed_label() -> &'static str {
    "Stage Changed"
}

fn amend_label() -> &'static str {
    "Amend Last Commit"
}

/// Converts Tk's 96-DPI font size to a LOGFONT character height.
fn gui_font_height(size: i16) -> i32 {
    let size = i32::from(size);
    if size > 0 {
        -((size * 96 + 36) / 72)
    } else {
        -(-size)
    }
}

unsafe fn font_line_height(window: Handle, font: Handle) -> i32 {
    let dc = unsafe { GetDC(window) };
    if dc.is_null() || font.is_null() {
        return gui_font_height(-16).unsigned_abs() as i32;
    }
    let previous = unsafe { SelectObject(dc, font) };
    let sample = wide("Ag");
    let mut size = Point { x: 0, y: 0 };
    unsafe {
        GetTextExtentPoint32W(dc, sample.as_ptr(), 2, &mut size);
        if !previous.is_null() {
            SelectObject(dc, previous);
        }
        ReleaseDC(window, dc);
    }
    size.y.max(8)
}

/// Owns the HFONTs created for `gui.fontui`/`gui.fontdiff` and frees them on drop.
struct GuiFontHandles {
    ui: Handle,
    diff: Handle,
    link: Handle,
    icon: Handle,
    ui_line: i32,
    diff_line: i32,
}

impl GuiFontHandles {
    unsafe fn new(window: Handle, ui: &GuiFont, diff: &GuiFont) -> Self {
        let icon = GuiFont {
            family: ui.family.clone(),
            size: -10,
            bold: true,
            italic: false,
        };
        let ui_handle = unsafe { create_gui_font(window, ui) };
        let diff_handle = unsafe { create_gui_font(window, diff) };
        let link = unsafe { create_gui_font_with_underline(window, ui, true) };
        let icon = unsafe { create_gui_font(window, &icon) };
        let ui_line = unsafe { font_line_height(window, ui_handle) };
        let diff_line = unsafe { font_line_height(window, diff_handle) };
        Self {
            ui: ui_handle,
            diff: diff_handle,
            link,
            icon,
            ui_line,
            diff_line,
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
        if !self.link.is_null() {
            let path = unsafe { GetDlgItem(window, i32::from(ID_DIFF_HEADER_PATH)) };
            if !path.is_null() {
                unsafe { SendMessageW(path, WM_SETFONT, self.link as usize, 1) };
            }
        }
        self.apply(&[], diff_controls);
    }
}

unsafe extern "system" fn repository_path_subclass_proc(
    window: Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
    _subclass_id: usize,
    _reference_data: usize,
) -> isize {
    if message == 0x0020 {
        let cursor = unsafe { LoadCursorW(null_mut(), 32649 as *const u16) };
        if !cursor.is_null() {
            unsafe { SetCursor(cursor) };
            return 1;
        }
    }
    if message == WM_LBUTTONUP {
        let parent = unsafe { GetParent(window) };
        let app = unsafe { GetWindowLongPtrW(parent, GWLP_USERDATA) } as *mut RefCell<App>;
        if !app.is_null()
            && let Ok(state) = (unsafe { &*app }).try_borrow()
        {
            if let Err(error) = state.repository.explore_working_copy() {
                set_text(state.status_text, &error.to_string());
            }
            return 0;
        }
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

unsafe extern "system" fn set_child_font(child: Handle, font: isize) -> i32 {
    unsafe { SendMessageW(child, WM_SETFONT, font as usize, 1) };
    1
}

thread_local! {
    /// The main window's `gui.fontui` HFONT, owned by `App::fonts`, reused by modal dialogs.
    static CURRENT_UI_FONT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

unsafe fn apply_modal_font(window: Handle) {
    let font = CURRENT_UI_FONT.get();
    if font != 0 {
        unsafe { EnumChildWindows(window, Some(set_child_font), font as isize) };
    }
}

unsafe fn window_ui_line_height(window: Handle) -> i32 {
    let dc = unsafe { GetDC(window) };
    if dc.is_null() {
        return 24;
    }
    let font = CURRENT_UI_FONT.get();
    let previous = if font == 0 {
        null_mut()
    } else {
        unsafe { SelectObject(dc, font as Handle) }
    };
    let text: Vec<u16> = "Ag".encode_utf16().collect();
    let mut size = Point { x: 0, y: 0 };
    unsafe {
        GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size);
        if !previous.is_null() {
            SelectObject(dc, previous);
        }
        ReleaseDC(window, dc);
    }
    size.y.max(24)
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

fn clamp_main_window_geometry(requested: GuiWindowGeometry, work: Rect) -> GuiWindowGeometry {
    let work_width = (work.right - work.left).max(1);
    let work_height = (work.bottom - work.top).max(1);
    let width = requested.width.max(640.min(work_width)).min(work_width);
    let height = requested.height.max(480.min(work_height)).min(work_height);
    GuiWindowGeometry {
        x: requested.x.clamp(work.left, work.right - width),
        y: requested.y.clamp(work.top, work.bottom - height),
        width,
        height,
    }
}

/// Applies the main window's UI font to a modal dialog, disables its owner, and shows it.
unsafe fn show_modal(parent: Handle, window: Handle) {
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    unsafe { apply_modal_font(window) };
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
        for font in [self.ui, self.diff, self.link, self.icon] {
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
    fn IsChild(parent: Handle, window: Handle) -> i32;
    fn IsWindowVisible(window: Handle) -> i32;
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
    fn IsIconic(window: Handle) -> i32;
    fn EnableMenuItem(menu: Handle, id: u32, flags: u32) -> i32;
    fn CheckMenuItem(menu: Handle, id: u32, flags: u32) -> u32;
    fn GetMenuItemCount(menu: Handle) -> i32;
    fn GetMenuItemID(menu: Handle, position: i32) -> u32;
    #[cfg(test)]
    fn GetSubMenu(menu: Handle, position: i32) -> Handle;
    #[cfg(test)]
    fn GetMenuState(menu: Handle, id: u32, flags: u32) -> u32;
    #[cfg(test)]
    fn GetMenuStringW(menu: Handle, id: u32, text: *mut u16, max: i32, flags: u32) -> i32;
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
    fn tk_font_sizes_use_tcl_96_dpi_semantics() {
        assert_eq!(gui_font_height(9), -12);
        assert_eq!(gui_font_height(10), -13);
        assert_eq!(gui_font_height(-14), -14);
    }

    #[test]
    fn story_details_message_includes_identity_state_and_description() {
        let details = StoryDetails {
            id: "191750".to_owned(),
            title: "Correct reserve duplication".to_owned(),
            state: "Active".to_owned(),
            description: "Acceptance criteria\n- No duplicates".to_owned(),
            url: "https://dev.azure.com/example/_workitems/edit/191750".to_owned(),
        };
        assert_eq!(
            story_details_message(&details),
            "Correct reserve duplication | Active\nWork item 191750\n\nAcceptance criteria\n- No duplicates"
        );
    }

    #[test]
    fn story_assignment_ids_are_positive_digits_without_leading_zeroes() {
        assert!(is_valid_story_id("191750"));
        assert!(!is_valid_story_id(""));
        assert!(!is_valid_story_id("0191750"));
        assert!(!is_valid_story_id("191750-fix"));
        assert!(!is_valid_story_id("+191750"));
        assert_eq!(
            repository_story_tab_label("reports", "t/191750-fix", Some("191750")),
            "Story 191750 | reports"
        );
        assert_eq!(repository_story_tab_label("other", "main", None), "other");
    }

    #[test]
    fn collapsed_story_tabs_keep_active_representative_and_hidden_count_mapping() {
        let repository = Repository::open(".").unwrap();
        let mut repos = (0..3)
            .map(|_| Win32RepoState::new(repository.clone()))
            .collect::<Vec<_>>();
        repos[0].current_head = "t/191750-a".to_owned();
        repos[1].current_head = "t/191750-b".to_owned();
        repos[2].current_head = "main".to_owned();
        let collapsed = ["191750".to_owned()].into_iter().collect();
        let collapsed_repositories = std::collections::HashSet::new();
        assert_eq!(
            repository_display_indices_from(
                &repos,
                1,
                true,
                &collapsed,
                false,
                &collapsed_repositories,
            ),
            [1, 2]
        );
        assert_eq!(
            repository_display_indices_from(
                &repos,
                2,
                true,
                &collapsed,
                false,
                &collapsed_repositories,
            ),
            [0, 2]
        );
        assert_eq!(
            repository_display_indices_from(
                &repos,
                1,
                false,
                &collapsed,
                false,
                &collapsed_repositories,
            ),
            [0, 1, 2]
        );
        let collapsed_repositories = [repository.common_dir().to_path_buf()]
            .into_iter()
            .collect();
        assert_eq!(
            repository_display_indices_from(
                &repos,
                1,
                false,
                &collapsed,
                true,
                &collapsed_repositories,
            ),
            [1]
        );
        assert_eq!(
            story_ids(&repos),
            ["191750".to_owned()].into_iter().collect()
        );
    }

    #[test]
    fn ctrl_shortcuts_map_to_win32_commands() {
        assert_eq!(TCN_SELCHANGE, 0xffff_fdd9);
        assert_eq!(win32_shortcut_command(VK_R, true, false), Some(ID_REFRESH));
        assert_eq!(win32_shortcut_command(VK_S, true, false), Some(ID_SIGN_OFF));
        assert_eq!(
            win32_shortcut_command(VK_RETURN, true, false),
            Some(ID_COMMIT)
        );
        assert_eq!(win32_shortcut_command(VK_R, false, false), None);
        assert_eq!(
            win32_shortcut_command(VK_F, true, false),
            Some(ID_DIFF_SEARCH_COMMAND)
        );
        assert_eq!(
            win32_shortcut_command(VK_F3, false, true),
            Some(ID_DIFF_PREVIOUS)
        );
        assert_eq!(
            win32_shortcut_command(VK_F5, false, true),
            Some(ID_RESCAN_ALL)
        );
        assert_eq!(
            win32_shortcut_command(VK_TAB, true, false),
            Some(ID_NEXT_REPOSITORY)
        );
        assert_eq!(
            win32_shortcut_command(VK_TAB, true, true),
            Some(ID_PREVIOUS_REPOSITORY)
        );
        assert_eq!(
            win32_shortcut_command(0x41, true, false),
            Some(ID_EDIT_SELECT_ALL)
        );
        assert_eq!(
            win32_shortcut_command(0x43, true, false),
            Some(ID_EDIT_COPY)
        );
        assert_eq!(
            win32_shortcut_command(0x59, true, false),
            Some(ID_EDIT_REDO)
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
        assert_eq!(navigated_list_index(-1, 4, false), 1);
        assert_eq!(navigated_list_index(-1, 4, true), 3);
        assert_eq!(navigated_list_index(0, 4, true), 0);
        assert_eq!(navigated_list_index(3, 4, false), 3);
        assert_eq!(
            partial_action_labels(false, 1),
            (
                "Stage Hunk For Commit",
                "Stage Line For Commit",
                "Revert Line"
            )
        );
        assert_eq!(
            partial_action_labels(true, 2),
            (
                "Unstage Hunk From Commit",
                "Unstage Lines From Commit",
                "Revert Lines"
            )
        );
        assert_eq!(win32_focus_target(0x31), Some(MainFocusTarget::Unstaged));
        assert_eq!(win32_focus_target(0x32), Some(MainFocusTarget::Staged));
        assert_eq!(win32_focus_target(0x33), Some(MainFocusTarget::Diff));
        assert_eq!(win32_focus_target(0x34), Some(MainFocusTarget::Commit));
        assert_eq!(win32_focus_target(0x35), None);
        assert_eq!(
            alt_focus_shortcut(WM_SYSKEYDOWN, 0x33),
            Some(MainFocusTarget::Diff)
        );
        assert_eq!(alt_focus_shortcut(WM_KEYDOWN, 0x33), None);
        assert!(modal_message_is_escape(&Message {
            window: null_mut(),
            message: WM_KEYDOWN,
            wparam: VK_ESCAPE,
            lparam: 0,
            time: 0,
            point: Point { x: 0, y: 0 },
        }));
        assert_eq!(utf16_to_byte_offset("a😀b", 2), 5);
        assert_eq!(utf16_to_byte_offset("a😀b", 3), 5);
        assert_eq!(win32_shortcut_command(0x54, true, false), Some(ID_STAGE));
    }

    #[test]
    fn refresh_progress_reports_scan_completion_without_overflow() {
        assert_eq!(refresh_progress(0, 0), None);
        assert_eq!(refresh_progress(4, 4), Some((0, 0)));
        assert_eq!(refresh_progress(4, 2), Some((2, 50)));
        assert_eq!(refresh_progress(4, 0), Some((4, 100)));
        assert_eq!(refresh_progress(4, 9), Some((0, 0)));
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
            file_content_bottom: 720,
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
        for x in [316, 324] {
            assert_eq!(
                pane_drag_at(x, 240, panes, bounds),
                Some(PaneDrag::FileColumn),
                "sash edge {x} should remain draggable"
            );
        }
        assert_eq!(pane_drag_at(315, 240, panes, bounds), None);
        assert_eq!(pane_drag_at(325, 240, panes, bounds), None);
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
    fn tracking_branch_names_strip_only_the_remote_name() {
        assert_eq!(
            tracking_branch_name("refs/remotes/origin/feature/nested"),
            Some("feature/nested")
        );
        assert_eq!(tracking_branch_name("main"), None);
    }

    #[test]
    fn win32_session_reads_supported_versions_and_restores_tab_state() {
        assert_eq!(parse_diff_renderer("rtf").unwrap(), DiffRenderer::Rtf);
        assert_eq!(
            parse_diff_renderer("virtual").unwrap(),
            DiffRenderer::Virtual
        );
        assert!(parse_diff_renderer("native").is_err());
        assert!(is_supported_win32_session_version(1));
        assert!(is_supported_win32_session_version(2));
        assert!(is_supported_win32_session_version(3));
        assert!(is_supported_win32_session_version(4));
        assert!(!is_supported_win32_session_version(5));
        let legacy: Win32SavedSession = serde_json::from_str(
            r#"{"version":1,"repositories":["C:\\repo"],"active_repository":"C:\\repo"}"#,
        )
        .unwrap();
        assert!(legacy.tabs.is_empty());
        let version_two: Win32SavedSession = serde_json::from_str(
            r#"{"version":2,"repositories":["C:\\repo"],"active_repository":"C:\\repo"}"#,
        )
        .unwrap();
        assert!(version_two.tabs.is_empty());

        let with_tabs: Win32SavedSession = serde_json::from_str(
            r#"{"version":1,"repositories":["C:\\repo"],"active_repository":"C:\\repo","tabs":[{"repository":"C:\\repo","commit_draft":"draft","amend_draft":true,"new_commit_draft":"original"}]}"#,
        )
        .unwrap();
        assert_eq!(with_tabs.tabs[0].commit_draft, "draft");
        assert!(with_tabs.tabs[0].amend_draft);
        assert_eq!(
            with_tabs.tabs[0].new_commit_draft.as_deref(),
            Some("original")
        );
        let with_story_grouping: Win32SavedSession = serde_json::from_str(
            r#"{"version":2,"repositories":["C:\\repo"],"active_repository":"C:\\repo","group_by_story":true,"tabs":[{"repository":"C:\\repo","story_override":"191750"}]}"#,
        )
        .unwrap();
        assert!(with_story_grouping.group_by_story);
        assert_eq!(
            with_story_grouping.tabs[0].story_override.as_deref(),
            Some("191750")
        );
        assert_eq!(with_story_grouping.tabs[0].current_branch, "");
        for grouping in ["repository", "story", "none"] {
            let version_three: Win32SavedSession = serde_json::from_str(&format!(
                r#"{{"version":3,"repositories":["C:\\repo"],"active_repository":"C:\\repo","tab_grouping":"{grouping}"}}"#
            ))
            .unwrap();
            assert_eq!(
                version_three.tab_grouping.as_deref(),
                Some(grouping),
                "v3 grouping should round-trip"
            );
        }
        let side_by_side: Win32SavedSession = serde_json::from_str(
            r#"{"version":4,"repositories":["C:\\repo"],"active_repository":"C:\\repo","diff_side_by_side":true}"#,
        )
        .unwrap();
        assert!(side_by_side.diff_side_by_side);
        assert_eq!(side_by_side.diff_renderer, DiffRenderer::Auto);
        let forced_rtf: Win32SavedSession = serde_json::from_str(
            r#"{"version":4,"repositories":["C:\\repo"],"active_repository":"C:\\repo","diff_renderer":"rtf"}"#,
        )
        .unwrap();
        assert_eq!(forced_rtf.diff_renderer, DiffRenderer::Rtf);
    }

    #[test]
    fn repository_tab_reorder_updates_active_index_without_losing_state() {
        let first = Win32RepoState::new(Repository::open(".").unwrap());
        let mut second = Win32RepoState::new(Repository::open(".").unwrap());
        second.commit_draft = "second".to_owned();
        let mut third = Win32RepoState::new(Repository::open(".").unwrap());
        third.commit_draft = "third".to_owned();
        let mut repos = vec![first, second, third];
        assert_eq!(reorder_repository(&mut repos, 0, 1), Some(1));
        assert_eq!(repos[0].commit_draft, "second");
        assert_eq!(repos[1].commit_draft, "");
        assert_eq!(repos[2].commit_draft, "third");
        assert_eq!(reorder_repository(&mut repos, 1, 2), Some(2));
        assert_eq!(repos[1].commit_draft, "third");
        assert_eq!(repos[2].commit_draft, "");
        assert_eq!(reorder_repository(&mut repos, 2, 0), Some(0));
        assert_eq!(repos[0].commit_draft, "");
        assert_eq!(repos[1].commit_draft, "second");
        assert_eq!(reorder_repository(&mut repos, 1, 1), None);
    }

    #[test]
    fn closing_tabs_selects_the_remaining_repository_deterministically() {
        assert_eq!(active_repository_after_close(1, 1, 2), 1);
        assert_eq!(active_repository_after_close(2, 1, 2), 1);
        assert_eq!(active_repository_after_close(0, 2, 2), 0);
        assert_eq!(active_repository_after_close(1, 0, 2), 0);
        assert_eq!(active_repository_after_close(0, 0, 1), 0);
    }

    #[test]
    fn repository_tab_labels_keep_tcl_short_names() {
        assert_eq!(repository_tab_label("git-gui", ""), "git-gui");
        assert_eq!(repository_tab_label("git-gui", "feature/tabs"), "git-gui");
        assert_eq!(
            repository_story_tab_label("git-gui", "feature/tabs", Some("191750")),
            "Story 191750 | git-gui"
        );
        assert_eq!(repository_tab_item_size(30, 28), (96, 38));
        assert_eq!(repository_tab_item_size(400, 28), (452, 38));
        assert_eq!(repository_tab_item_size(400, 100), (586, 44));
    }

    #[test]
    fn repository_tabs_use_tcl_selected_and_unselected_colors() {
        assert_eq!(repository_tab_colors(true), (0x00ff_ffff, 0x00a6_a6a6));
        assert_eq!(repository_tab_colors(false), (0x00d9_d9d9, 0x00bf_bfbf));
        let item = Rect {
            left: 0,
            top: 0,
            right: 120,
            bottom: 36,
        };
        assert_eq!(
            repository_tab_face(item, true),
            Rect {
                left: 2,
                top: 2,
                right: 118,
                bottom: 36,
            }
        );
        assert_eq!(
            repository_tab_face(item, false),
            Rect {
                left: 2,
                top: 2,
                right: 118,
                bottom: 34,
            }
        );
    }

    #[test]
    fn file_status_badges_are_semantic_not_raw_porcelain_codes() {
        let modified = FileStatus {
            path: PathBuf::from("modified.txt"),
            index_status: ' ',
            worktree_status: 'M',
            is_submodule: false,
        };
        let untracked = FileStatus {
            path: PathBuf::from("new.txt"),
            index_status: '?',
            worktree_status: '?',
            is_submodule: false,
        };
        let staged = FileStatus {
            index_status: 'A',
            ..modified.clone()
        };
        assert_eq!(file_status_glyph(&modified, false), '•');
        assert_eq!(file_status_glyph(&untracked, false), '?');
        assert_eq!(file_status_glyph(&staged, true), '✓');
    }

    #[test]
    fn diff_header_uses_shared_file_status_descriptions() {
        let status = FileStatus {
            path: PathBuf::from("sample.txt"),
            index_status: ' ',
            worktree_status: 'M',
            is_submodule: false,
        };
        assert_eq!(
            file_status_description(&status, false),
            "Modified, not staged"
        );
        assert_eq!(
            file_status_description(
                &FileStatus {
                    index_status: 'A',
                    worktree_status: ' ',
                    ..status
                },
                true
            ),
            "Staged for commit"
        );
    }

    #[test]
    fn repository_tab_menu_lists_linked_worktrees_in_a_submenu() {
        const MF_BYPOSITION: u32 = 0x0400;
        const MF_GRAYED: u32 = 0x0001;
        const MF_CHECKED: u32 = 0x0008;
        let root = std::env::temp_dir().join(format!(
            "git-gui-win32-worktree-menu-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let main = root.join("main");
        let linked = root.join("linked & spaced");
        fs::create_dir_all(&main).unwrap();
        let git = |args: &[&str]| {
            let output = background_command("git")
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(&main)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        git(&["init", "-q"]);
        git(&["commit", "-q", "--allow-empty", "-m", "initial"]);
        git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature",
            linked.to_str().unwrap(),
        ]);
        let repository = Repository::open(&main).unwrap();

        let menu = unsafe { CreatePopupMenu() };
        let paths = unsafe { append_worktree_submenu(&repository, false, menu) };
        let label = |menu: Handle, position: i32| {
            let mut buffer = [0u16; 512];
            let length = unsafe {
                GetMenuStringW(
                    menu,
                    position as u32,
                    buffer.as_mut_ptr(),
                    512,
                    MF_BYPOSITION,
                )
            };
            String::from_utf16_lossy(&buffer[..length.max(0) as usize])
        };
        assert_eq!(unsafe { GetMenuItemCount(menu) }, 2);
        assert_eq!(label(menu, 1), "&Worktrees");
        let submenu = unsafe { GetSubMenu(menu, 1) };
        assert!(!submenu.is_null());
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0], repository.root());
        let linked_root = paths[1].clone();
        assert!(label(submenu, 1).contains("linked && spaced\tfeature"));
        for (position, current) in [(0, true), (1, false)] {
            assert_eq!(
                unsafe { GetMenuItemID(submenu, position) },
                u32::from(WORKTREE_MENU_COMMAND_BASE) + position as u32
            );
            let state = unsafe { GetMenuState(submenu, position as u32, MF_BYPOSITION) };
            assert_eq!(state & MF_CHECKED != 0, current);
            assert_eq!(state & MF_GRAYED, 0);
        }
        assert_eq!(label(submenu, 3), "Manage Worktrees...");
        assert_eq!(
            unsafe { GetMenuItemID(submenu, 3) },
            u32::from(ID_WORKTREES)
        );
        unsafe { DestroyMenu(menu) };

        let busy_menu = unsafe { CreatePopupMenu() };
        unsafe { append_worktree_submenu(&repository, true, busy_menu) };
        let submenu = unsafe { GetSubMenu(busy_menu, 1) };
        let state = |position: u32| unsafe { GetMenuState(submenu, position, MF_BYPOSITION) };
        assert_eq!(state(0) & MF_GRAYED, 0, "current worktree stays readable");
        assert_ne!(state(1) & MF_GRAYED, 0);
        assert_ne!(state(3) & MF_GRAYED, 0);
        unsafe { DestroyMenu(busy_menu) };

        git(&[
            "worktree",
            "remove",
            "--force",
            linked_root.to_str().unwrap(),
        ]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn worktree_tab_menu_labels_escape_mnemonics_and_map_popup_commands() {
        let worktree = WorktreeInfo {
            path: PathBuf::from(r"C:\Repos\R&D"),
            head: None,
            branch: Some("t/1-a&b".to_owned()),
            detached: false,
            bare: false,
            locked: true,
            lock_reason: Some("usb".to_owned()),
            prunable: true,
            prunable_reason: None,
        };
        assert_eq!(
            worktree_menu_label(&worktree),
            "C:\\Repos\\R&&D\tt/1-a&&b (locked) (prunable)"
        );
        let detached = WorktreeInfo {
            branch: None,
            detached: true,
            locked: false,
            prunable: false,
            ..worktree
        };
        assert_eq!(
            worktree_menu_label(&detached),
            "C:\\Repos\\R&&D\tdetached HEAD"
        );
        assert_eq!(
            worktree_menu_command_index(WORKTREE_MENU_COMMAND_BASE + 3),
            Some(3)
        );
        assert_eq!(worktree_menu_command_index(ID_WORKTREES), None);
        assert_eq!(
            worktree_menu_command_index(
                WORKTREE_MENU_COMMAND_BASE + WORKTREE_MENU_COMMAND_COUNT as u16
            ),
            None
        );
    }

    #[test]
    fn recent_repositories_merge_case_insensitively_and_prefer_latest_paths() {
        assert_eq!(
            recent_repository_command_index(RECENT_REPOSITORY_COMMAND_BASE),
            Some(0)
        );
        assert_eq!(
            recent_repository_command_index(RECENT_REPOSITORY_COMMAND_BASE + 7),
            Some(7)
        );
        assert_eq!(
            recent_repository_command_index(
                RECENT_REPOSITORY_COMMAND_BASE + RECENT_REPOSITORY_COMMAND_COUNT as u16
            ),
            None
        );
        let open = [r"C:\Repos\git-gui-rust".to_owned()];
        let configured = [
            r"c:\repos\git-gui-rust".to_owned(),
            r"C:\Repos\git-gui".to_owned(),
        ];
        assert_eq!(
            merge_recent_repository_paths(&open, &configured, 10),
            [r"C:\Repos\git-gui", r"c:\repos\git-gui-rust"]
        );
        assert!(merge_recent_repository_paths(&open, &configured, 0).is_empty());
    }

    #[test]
    fn pinned_repositories_precede_recent_and_survive_the_recent_limit() {
        let pinned = vec![r"C:\Repos\A".into(), r"c:/repos/a".into(), "old".into()];
        let recent = vec!["other".into(), r"c:\repos\a".into(), "new".into()];
        assert_eq!(
            pinned_and_recent_repository_paths(&pinned, &[], &recent, 1),
            [r"C:\Repos\A", "old", "new"]
        );
        assert_eq!(
            pinned_and_recent_repository_paths(&pinned, &[], &recent, 0),
            [r"C:\Repos\A", "old"]
        );
    }

    #[test]
    fn recent_menu_check_hit_distinguishes_check_gutter_from_path() {
        let rect = Rect {
            left: 100,
            top: 200,
            right: 500,
            bottom: 230,
        };
        assert!(recent_menu_check_hit(rect, Point { x: 101, y: 210 }, 24));
        assert!(recent_menu_check_hit(rect, Point { x: 123, y: 210 }, 24));
        assert!(!recent_menu_check_hit(rect, Point { x: 124, y: 210 }, 24));
        assert!(!recent_menu_check_hit(rect, Point { x: 100, y: 230 }, 24));
        assert!(!recent_menu_check_hit(rect, Point { x: 99, y: 210 }, 24));
        assert!(!recent_menu_check_hit(rect, Point { x: 100, y: 210 }, 0));
    }

    #[test]
    fn recent_menu_pin_updates_checkmarks_without_rebuilding_items() {
        let config = std::env::temp_dir().join(format!(
            "git-gui-menu-pins-{}-{}.config",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let git = || {
            let mut command = background_command("git");
            command.env("GIT_CONFIG_GLOBAL", &config);
            command
        };
        let menu = unsafe { CreatePopupMenu() };
        assert!(!menu.is_null());
        for (index, label) in ["first", "second"].iter().enumerate() {
            assert_ne!(
                unsafe {
                    AppendMenuW(
                        menu,
                        0,
                        usize::from(RECENT_REPOSITORY_COMMAND_BASE) + index,
                        wide(label).as_ptr(),
                    )
                },
                0
            );
        }
        assert!(unsafe { toggle_recent_menu_pin(menu, 1, "second", &git) }.unwrap());
        assert_eq!(
            unsafe { GetMenuState(menu, u32::from(RECENT_REPOSITORY_COMMAND_BASE) + 1, 0) }
                & 0x0008,
            0x0008
        );
        assert!(unsafe { toggle_recent_menu_pin(menu, 0, "first", &git) }.unwrap());
        assert!(!unsafe { toggle_recent_menu_pin(menu, 1, "second", &git) }.unwrap());
        assert_eq!(
            unsafe { GetMenuState(menu, u32::from(RECENT_REPOSITORY_COMMAND_BASE) + 1, 0) }
                & 0x0008,
            0
        );
        assert_eq!(unsafe { GetMenuItemCount(menu) }, 2);
        assert_eq!(read_pinned_repository_paths_with(&git).unwrap(), ["first"]);
        unsafe { DestroyMenu(menu) };
        fs::remove_file(config).unwrap();
    }

    #[test]
    fn pinned_repositories_persist_and_unpin_case_insensitive_duplicates() {
        let config = std::env::temp_dir().join(format!(
            "git-gui-pins-{}-{}.config",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let git = || {
            let mut command = background_command("git");
            command.env("GIT_CONFIG_GLOBAL", &config);
            command
        };
        let path = r"C:\Repos\R&D [1]";
        assert!(toggle_pinned_repository_with(path, &git).unwrap());
        assert_eq!(read_pinned_repository_paths_with(&git).unwrap(), [path]);
        for value in [r"c:/repos/r&d [1]", r"C:\Repos\R&D [10]", path] {
            assert!(
                git()
                    .args(["config", "--global", "--add", "gui.pinnedrepo", value])
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let original = read_pinned_repository_paths_with(&git).unwrap();
        let selected = vec![
            r"C:\Repos\R&D [10]".to_owned(),
            "another".to_owned(),
            "third".to_owned(),
        ];
        save_pinned_repositories_with(&original, &selected, &git).unwrap();
        assert_eq!(read_pinned_repository_paths_with(&git).unwrap(), selected);
        assert!(save_pinned_repositories_with(&original, &[], &git).is_err());
        assert_eq!(read_pinned_repository_paths_with(&git).unwrap(), selected);
        for desired in [
            vec!["third", "another", r"C:\Repos\R&D [10]"],
            vec!["another", "new", "third"],
            vec!["third", "new", "another"],
            vec![],
        ] {
            let current = read_pinned_repository_paths_with(&git).unwrap();
            let desired = desired.into_iter().map(str::to_owned).collect::<Vec<_>>();
            save_pinned_repositories_with(&current, &desired, &git).unwrap();
            assert_eq!(read_pinned_repository_paths_with(&git).unwrap(), desired);
        }
        fs::write(
            &config,
            "[gui]\n\tpinnedrepo = A\n\tpinnedrepo = B\n\tpinnedrepo = A\n",
        )
        .unwrap();
        let current = read_pinned_repository_paths_with(&git).unwrap();
        let desired = vec!["B".to_owned(), "A".to_owned()];
        save_pinned_repositories_with(&current, &desired, &git).unwrap();
        assert_eq!(read_pinned_repository_paths_with(&git).unwrap(), desired);
        let entries = (0..100)
            .map(|index| format!("\tpinnedrepo = repository-{index}\n"))
            .collect::<String>();
        fs::write(&config, format!("[gui]\n{entries}")).unwrap();
        assert!(toggle_pinned_repository_with("another", &git).is_err());
        assert!(!toggle_pinned_repository_with("repository-0", &git).unwrap());
        assert!(toggle_pinned_repository_with("another", &git).unwrap());
        fs::remove_file(config).unwrap();
    }

    #[test]
    fn spelling_choices_keep_issues_without_suggestions_and_cap_each_issue() {
        let issues = vec![
            SpellCheckIssue {
                line: 1,
                word: "teh".to_owned(),
                character_offset: 0,
                suggestions: (0..7).map(|index| format!("suggestion-{index}")).collect(),
            },
            SpellCheckIssue {
                line: 3,
                word: "unknown".to_owned(),
                character_offset: 2,
                suggestions: Vec::new(),
            },
        ];
        let choices = spelling_choices(&issues);
        assert_eq!(choices.len(), 6);
        assert_eq!(choices[0].suggestion.as_deref(), Some("suggestion-0"));
        assert_eq!(choices[4].suggestion.as_deref(), Some("suggestion-4"));
        assert!(choices[5].suggestion.is_none());
    }

    #[test]
    fn commit_comment_ranges_respect_prefix_and_utf16_offsets() {
        assert_eq!(
            commit_comment_ranges("Subject\n# comment\n;; skip\n", "#"),
            vec![(8, 17)]
        );
        assert_eq!(
            commit_comment_ranges("Fix café\n;; comment\n", ";;"),
            vec![(9, 19)]
        );
    }

    #[test]
    fn repository_operations_create_and_clone_local_repositories() {
        let root = std::env::temp_dir().join(format!(
            "git-gui-win32-repository-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let created_path = root.join("created");
        let created =
            run_repository_operation(RepositoryPromptOperation::Create(created_path.clone()));
        assert_eq!(created.results.len(), 1);
        assert_eq!(created.results[0].0, created_path);
        assert!(created.results[0].1.is_ok());

        let cloned_path = root.join("cloned");
        let cloned = run_repository_operation(RepositoryPromptOperation::Clone {
            source: created_path.to_string_lossy().into_owned(),
            path: cloned_path.clone(),
            mode: CloneMode::FullCopy,
            recursive: false,
        });
        assert_eq!(cloned.results.len(), 1);
        assert_eq!(cloned.results[0].0, cloned_path);
        assert!(cloned.results[0].1.is_ok());
        fs::remove_dir_all(root).unwrap();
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
    fn restored_window_geometry_stays_on_visible_work_area() {
        let work = Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        assert_eq!(
            clamp_main_window_geometry(
                GuiWindowGeometry {
                    x: -32_000,
                    y: -32_000,
                    width: 1600,
                    height: 800,
                },
                work,
            ),
            GuiWindowGeometry {
                x: 0,
                y: 0,
                width: 1600,
                height: 800,
            }
        );
        assert_eq!(
            clamp_main_window_geometry(
                GuiWindowGeometry {
                    x: 1700,
                    y: 900,
                    width: 500,
                    height: 300,
                },
                work,
            ),
            GuiWindowGeometry {
                x: 1280,
                y: 600,
                width: 640,
                height: 480,
            }
        );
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
        let metadata = LastCommitMetadata {
            author: "Rust Git GUI Test <rust-git-gui@example.invalid>".to_owned(),
            author_date: "2026-11-19 16:10:02 -0500".to_owned(),
            parent_count: 1,
        };
        assert_eq!(
            active_commit_message_label(true, false, false, Some(&metadata)),
            "Amended Commit Message:   Author: Rust Git GUI Test <rust-git-gui@example.invalid>   Date: 2026-11-19 16:10:02 -0500"
        );
        assert_eq!(
            active_commit_message_label(
                true,
                false,
                false,
                Some(&LastCommitMetadata {
                    parent_count: 0,
                    ..metadata.clone()
                })
            ),
            "Amended Initial Commit Message:   Author: Rust Git GUI Test <rust-git-gui@example.invalid>   Date: 2026-11-19 16:10:02 -0500"
        );
        assert_eq!(
            active_commit_message_label(
                true,
                false,
                false,
                Some(&LastCommitMetadata {
                    parent_count: 2,
                    ..metadata
                })
            ),
            "Amended Merge Commit Message:   Author: Rust Git GUI Test <rust-git-gui@example.invalid>   Date: 2026-11-19 16:10:02 -0500"
        );
        assert_eq!(
            active_commit_message_label(false, true, false, None),
            "Merge Commit Message:"
        );
        assert_eq!(
            active_commit_message_label(false, false, true, None),
            "Initial Commit Message:"
        );
        assert_eq!(main_window_diff_header_color(), 0x0000_d7_ff);
        let about = about_text();
        assert!(about.contains("Win32"));
        assert!(about.contains("Rich Edit 5.0"));
        assert!(about.contains("windows-sys 0.61"));
        let root = std::path::Path::new(r"C:\Repos\git-gui-rust");
        assert_eq!(
            main_window_title(root),
            format!(
                "git-gui-rust - Git GUI Rust v{} (C:\\Repos\\git-gui-rust)",
                env!("CARGO_PKG_VERSION")
            )
        );
        assert_eq!(
            selected_file_path_text(root, std::path::Path::new(r"rust\src\win32.rs"), true),
            "C:/Repos/git-gui-rust/rust/src/win32.rs"
        );
        assert!(matches!(WM_MBUTTONUP, 0x0208));
        assert!(matches!(WM_MBUTTONDBLCLK, 0x0209));
    }

    #[test]
    fn colored_file_headers_have_tcl_text_inset() {
        let source = Rect {
            left: 8,
            top: 100,
            right: 300,
            bottom: 128,
        };
        assert_eq!(
            colored_header_text_rect(ID_UNSTAGED_LABEL, source),
            Rect { left: 12, ..source }
        );
        assert_eq!(
            colored_header_text_rect(ID_DIFF_HEADER_FILE, source),
            source
        );
    }

    #[test]
    fn redraw_batches_restore_drawing_after_updates_and_panics() {
        use std::cell::RefCell;
        use std::panic::{AssertUnwindSafe, catch_unwind};

        let events = RefCell::new(Vec::new());
        let value = with_redraw_suspended(
            |enabled| events.borrow_mut().push(enabled),
            || {
                events.borrow_mut().push(false);
                42
            },
        );
        assert_eq!(value, 42);
        assert_eq!(*events.borrow(), [false, false, true]);

        events.borrow_mut().clear();
        let panic = catch_unwind(AssertUnwindSafe(|| {
            with_redraw_suspended(
                |enabled| events.borrow_mut().push(enabled),
                || panic!("update failed"),
            )
        }));
        assert!(panic.is_err());
        assert_eq!(*events.borrow(), [false, true]);
    }

    #[test]
    fn focus_rescan_only_occurs_after_focus_was_lost() {
        assert!(!window_focus_regained(false, None, true));
        assert!(!window_focus_regained(false, Some(false), true));
        assert!(window_focus_regained(true, Some(false), true));
        assert!(!window_focus_regained(true, Some(true), true));
    }

    #[test]
    fn diff_display_keeps_hunks_and_highlights_changes() {
        let diff = "diff --git a/demo.txt b/demo.txt\nindex 111..222 100644\n--- a/demo.txt\n+++ b/demo.txt\n@@ -1 +1 @@\n-old\n+new\n";
        assert_eq!(diff_display_text(diff), "@@ -1 +1 @@\n-old\n+new\n");
        assert!(diff_is_binary(
            "Binary files a/data.bin and b/data.bin differ\n"
        ));
        assert!(diff_is_binary("GIT binary patch\nliteral 4\n"));
        assert!(!diff_is_binary("@@ -1 +1 @@\n-old\n+new\n"));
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
            diff_line_numbers(
                "@@ -10,3 +20,4 @@\n context\n-old\n+new\n\\ No newline at end of file\n+extra\n"
            ),
            [
                "",
                "   10    20",
                "   11      ",
                "         21",
                "",
                "         22"
            ]
        );
        assert_eq!(diff_change_positions("one\n@@ a\nx\n@@ b\ny\n"), vec![1, 3]);
    }

    #[test]
    fn diff_render_tracks_utf16_offsets_as_text_grows() {
        let mut render = DiffRender {
            text: String::new(),
            utf16_len: 0,
            formats: Vec::new(),
            lines: Vec::new(),
        };
        render.append("ascii");
        render.append_char('\u{1f980}');
        let emoji_start = render.utf16_len - '\u{1f980}'.len_utf16();
        render.append(" | more");
        assert_eq!(emoji_start, 5);
        assert_eq!(render.utf16_len, render.text.encode_utf16().count());
    }

    #[test]
    fn rich_edit_rtf_stream_escapes_text_and_preserves_styles() {
        let render = DiffRender {
            text: "head \u{1f980} {x}\\\n".to_owned(),
            utf16_len: "head \u{1f980} {x}\\\n".encode_utf16().count(),
            formats: vec![(5, 7, DiffLineStyle::Addition)],
            lines: Vec::new(),
        };
        let rtf = String::from_utf8(
            diff_render_rtf(&render, "Consolas", 20, CFE_BOLD | CFE_ITALIC, false).unwrap(),
        )
        .unwrap();
        assert!(rtf.starts_with("{\\rtf1\\ansi"));
        assert!(rtf.contains("\\u-10178?\\u-8832?"));
        assert!(rtf.contains("\\{x\\}"));
        assert!(rtf.contains("\\\\"));
        assert!(rtf.contains("\\cf2\\highlight5"));
        assert!(rtf.contains("\\b\\i\\cf2\\highlight5"));
        assert!(rtf.contains("\\cf0\\highlight0"));
        // COLORREF is 0x00BBGGRR: removal text is dark red and the hunk tint is lavender.
        assert!(rtf.contains(
            "{\\colortbl;\\red107\\green47\\blue153;\\red0\\green100\\blue0;\\red180\\green0\\blue0;\\red232\\green222\\blue242;\\red230\\green255\\blue230;\\red255\\green230\\blue230;}"
        ));
        assert!(rtf.ends_with('}'));
    }

    #[test]
    fn rich_edit_rtf_stream_rejects_invalid_ranges() {
        let render = DiffRender {
            text: "short".to_owned(),
            utf16_len: 5,
            formats: vec![(0, 99, DiffLineStyle::Removal)],
            lines: Vec::new(),
        };
        assert_eq!(
            diff_render_rtf(&render, "Consolas", 20, 0, false).unwrap_err(),
            "Rich Edit format range exceeds rendered text"
        );
    }

    #[test]
    fn rich_edit_rtf_preserves_lone_and_paired_carriage_returns() {
        let text = "one\rtwo\r\nthree\n";
        let render = DiffRender {
            text: text.to_owned(),
            utf16_len: text.encode_utf16().count(),
            formats: Vec::new(),
            lines: Vec::new(),
        };
        let rtf =
            String::from_utf8(diff_render_rtf(&render, "Consolas", 20, 0, false).unwrap()).unwrap();
        assert_eq!(rtf.matches("\\par").count(), 3);
    }

    #[test]
    fn edit_stream_has_windows_packed_layout() {
        assert_eq!(std::mem::size_of::<EditStreamW>(), 20);
        assert_eq!(std::mem::offset_of!(EditStreamW, error), 8);
        assert_eq!(std::mem::offset_of!(EditStreamW, callback), 12);
    }

    #[test]
    fn diff_hunk_tooltip_explains_old_and_new_ranges() {
        assert_eq!(
            diff_hunk_tooltip("@@ -0,0 +1,50 @@"),
            Some(
                "Original file: no lines at position 0.\nUpdated file: lines 1 through 50."
                    .to_owned()
            )
        );
        assert_eq!(
            diff_hunk_tooltip("@@ -10,3 +20 @@ configure"),
            Some(
                "Original file: lines 10 through 12.\nUpdated file: line 20.\nContext: configure"
                    .to_owned()
            )
        );
        assert!(diff_hunk_tooltip("ordinary text").is_none());
        assert!(diff_hunk_tooltip("@@ malformed @@").is_none());
    }

    #[test]
    fn large_diffs_keep_full_highlighting_through_1024_ranges() {
        assert!(should_style_large_diff_range(100, DiffLineStyle::Addition));
        assert!(should_style_large_diff_range(300, DiffLineStyle::Removal));
        assert!(should_style_large_diff_range(1024, DiffLineStyle::Addition));
        assert!(!should_style_large_diff_range(1025, DiffLineStyle::Removal));
        assert!(should_style_large_diff_range(1025, DiffLineStyle::Hunk));
    }

    #[test]
    fn large_unified_diff_renders_each_line_once() {
        let diff =
            "@@ -1,300 +1,300 @@\n".to_owned() + &"-old\n".repeat(300) + &"+new\n".repeat(300);
        let render = unified_diff_render(&diff);
        assert_eq!(render.text.lines().count(), 601);
        assert_eq!(
            render
                .formats
                .iter()
                .filter(|(_, _, style)| *style == DiffLineStyle::Removal)
                .count(),
            300
        );
        assert_eq!(
            render
                .formats
                .iter()
                .filter(|(_, _, style)| *style == DiffLineStyle::Addition)
                .count(),
            300
        );
    }

    #[test]
    fn selected_source_lines_resolve_to_changes_in_one_pass() {
        let source = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,3 +1,3 @@\n ctx\n-old\n+new\n@@ -9 +9 @@\n-gone\n";
        assert_eq!(
            diff_changes_at_source_lines(source, [8, 1, 5, 4, 6, 5, 99]),
            [
                (0, "-old".to_owned()),
                (1, "+new".to_owned()),
                (2, "-gone".to_owned()),
            ]
        );
        assert!(diff_changes_at_source_lines(source, [0, 1, 2, 3, 4, 7]).is_empty());
        assert_eq!(
            diff_lines_at_source_lines(source, [8, 4, 5, 4, 3, 99]),
            ["@@ -1,3 +1,3 @@", " ctx", "-old", "-gone"]
        );
    }

    #[test]
    fn diff_tabs_expand_to_tcl_stops_for_display_and_side_by_side_alignment() {
        assert_eq!(expand_diff_tabs("\tx", 0, 8), "        x");
        assert_eq!(expand_diff_tabs("ab\tx", 0, 8), "ab      x");
        assert_eq!(expand_diff_tabs("+\tx", 1, 8), "+        x");
        assert_eq!(expand_diff_tabs("ab\tx", 0, 4), "ab  x");
        assert_eq!(diff_tab_columns("+\tx", 1, 8), 10);
        assert_eq!(diff_tab_columns("plain", 1, 8), 5);
        let render =
            side_by_side_diff_render_with_tab_size("@@ -1,2 +1,2 @@\n-\told\n+\tnew\n \tsame\n", 8);
        let rows = render.text.lines().skip(1).collect::<Vec<_>>();
        assert!(rows.iter().all(|row| !row.contains('\t')));
        let separators = rows.iter().map(|row| row.find(" │ ")).collect::<Vec<_>>();
        assert!(separators.iter().all(|index| *index == separators[0]));
        assert!(rows[0].contains("        old"));
    }

    #[test]
    fn virtual_diff_selection_maps_visible_rows_to_source_lines() {
        let lines = [10, 11, 12]
            .into_iter()
            .map(|source_line| VirtualDiffLine {
                text: source_line.to_string(),
                gutter: String::new(),
                style: None,
                right_style: None,
                inline_change: None,
                right_inline_change: None,
                split_at: None,
                old_source_line: Some(source_line),
                new_source_line: Some(source_line),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            virtual_diff_selected_source_lines(&lines, &[0, 2]),
            [10, 12]
        );
        assert!(virtual_diff_selected_source_lines(&lines, &[99]).is_empty());
    }

    #[test]
    fn virtual_diff_accessibility_names_describe_kind_and_source() {
        let line = VirtualDiffLine {
            text: "old │ new".to_owned(),
            gutter: "     4".to_owned(),
            style: Some(DiffLineStyle::Removal),
            right_style: Some(DiffLineStyle::Addition),
            inline_change: Some((0, 3)),
            right_inline_change: Some((6, 9)),
            split_at: Some(4),
            old_source_line: Some(9),
            new_source_line: Some(12),
        };
        assert_eq!(
            virtual_diff_accessible_text(&line),
            "Replacement: source lines 10 and 13: old │ new"
        );
        let lines = [line];
        assert_eq!(
            virtual_diff_row_name(&lines, true, 1).as_deref(),
            Some("Replacement: source lines 10 and 13: old │ new")
        );
        assert_eq!(
            virtual_diff_accessible_text_with_selection(&lines[0], false, true),
            "Replacement: source lines 10 and 13: old │ new Text selection."
        );
        assert_eq!(
            virtual_diff_accessible_text_with_selection(&lines[0], true, false),
            "Replacement: source lines 10 and 13: old │ new Selected for staging."
        );
        assert_eq!(virtual_diff_row_name(&lines, true, 0), None);
        assert_eq!(virtual_diff_row_name(&lines, true, 2), None);
        assert_eq!(virtual_diff_row_name(&lines, false, 1), None);
    }

    #[test]
    fn virtual_character_selection_copies_forward_and_reverse_ranges() {
        let lines = ["alpha", "middle", "omega"]
            .into_iter()
            .enumerate()
            .map(|(source_line, text)| VirtualDiffLine {
                text: text.to_owned(),
                gutter: String::new(),
                style: None,
                right_style: None,
                inline_change: None,
                right_inline_change: None,
                split_at: None,
                old_source_line: Some(source_line),
                new_source_line: Some(source_line),
            })
            .collect::<Vec<_>>();
        let forward = VirtualTextSelection {
            anchor: VirtualTextPosition { row: 0, byte: 2 },
            caret: VirtualTextPosition { row: 2, byte: 3 },
            dragging: false,
        };
        assert_eq!(
            virtual_text_selection_copy(&lines, Some(forward)).as_deref(),
            Some("pha\nmiddle\nome")
        );
        let reverse = VirtualTextSelection {
            anchor: forward.caret,
            caret: forward.anchor,
            dragging: false,
        };
        assert_eq!(
            virtual_text_selection_copy(&lines, Some(reverse)).as_deref(),
            Some("pha\nmiddle\nome")
        );
        assert_eq!(
            virtual_text_selection_for_row(Some(forward), 3, 1, 6),
            Some((0, 6))
        );
        assert_eq!(
            virtual_text_selection_for_row(Some(forward), 3, 0, 5),
            Some((2, 5))
        );
        assert_eq!(
            virtual_text_selection_for_row(Some(forward), 3, 2, 5),
            Some((0, 3))
        );
    }

    #[test]
    fn virtual_character_selection_is_empty_when_anchor_equals_caret() {
        let lines = [VirtualDiffLine {
            text: "text".to_owned(),
            gutter: String::new(),
            style: None,
            right_style: None,
            inline_change: None,
            right_inline_change: None,
            split_at: None,
            old_source_line: Some(0),
            new_source_line: Some(0),
        }];
        let position = VirtualTextPosition { row: 0, byte: 2 };
        assert!(
            virtual_text_selection_copy(
                &lines,
                Some(VirtualTextSelection {
                    anchor: position,
                    caret: position,
                    dragging: false,
                })
            )
            .is_none()
        );
    }

    #[test]
    fn virtual_character_selection_moves_by_unicode_and_row_boundaries() {
        let lines = ["aβ", "longer", ""]
            .into_iter()
            .map(|text| VirtualDiffLine {
                text: text.to_owned(),
                gutter: String::new(),
                style: None,
                right_style: None,
                inline_change: None,
                right_inline_change: None,
                split_at: None,
                old_source_line: None,
                new_source_line: None,
            })
            .collect::<Vec<_>>();
        let start = VirtualTextPosition { row: 0, byte: 0 };
        assert_eq!(
            virtual_text_move(&lines, start, VK_RIGHT),
            VirtualTextPosition { row: 0, byte: 1 }
        );
        assert_eq!(
            virtual_text_move(&lines, VirtualTextPosition { row: 0, byte: 1 }, VK_RIGHT),
            VirtualTextPosition { row: 0, byte: 3 }
        );
        assert_eq!(
            virtual_text_move(&lines, VirtualTextPosition { row: 0, byte: 3 }, VK_RIGHT),
            VirtualTextPosition { row: 1, byte: 0 }
        );
        assert_eq!(
            virtual_text_move(&lines, VirtualTextPosition { row: 1, byte: 2 }, VK_UP),
            VirtualTextPosition { row: 0, byte: 3 }
        );
        assert_eq!(
            virtual_text_move(&lines, VirtualTextPosition { row: 1, byte: 4 }, VK_DOWN),
            VirtualTextPosition { row: 2, byte: 0 }
        );
        assert_eq!(
            virtual_text_move(&lines, VirtualTextPosition { row: 1, byte: 4 }, VK_HOME),
            VirtualTextPosition { row: 1, byte: 0 }
        );
        assert_eq!(
            virtual_text_move(&lines, VirtualTextPosition { row: 1, byte: 4 }, VK_END),
            VirtualTextPosition { row: 1, byte: 6 }
        );
        assert_eq!(
            virtual_text_move_extended(
                &lines,
                VirtualTextPosition { row: 1, byte: 6 },
                VK_LEFT,
                true,
                2
            ),
            VirtualTextPosition { row: 1, byte: 0 }
        );
        assert_eq!(
            virtual_text_move_extended(
                &lines,
                VirtualTextPosition { row: 1, byte: 0 },
                VK_RIGHT,
                true,
                2
            ),
            VirtualTextPosition { row: 1, byte: 6 }
        );
        assert_eq!(
            virtual_text_move_extended(
                &lines,
                VirtualTextPosition { row: 0, byte: 0 },
                VK_NEXT,
                false,
                2
            ),
            VirtualTextPosition { row: 2, byte: 0 }
        );
        assert_eq!(
            virtual_text_move_extended(
                &lines,
                VirtualTextPosition { row: 1, byte: 3 },
                VK_HOME,
                true,
                2
            ),
            VirtualTextPosition { row: 0, byte: 0 }
        );
        assert_eq!(
            virtual_text_move_extended(
                &lines,
                VirtualTextPosition { row: 1, byte: 3 },
                VK_END,
                true,
                2
            ),
            VirtualTextPosition { row: 2, byte: 0 }
        );
        assert_eq!(virtual_text_word_range("alpha_beta + gamma", 4), (0, 10));
        assert_eq!(virtual_text_word_range("alpha_beta + gamma", 11), (11, 12));
        assert_eq!(virtual_text_word_range("alpha_beta + gamma", 13), (13, 18));
        let converted =
            diff_renderer_position(&lines, VirtualTextPosition { row: 0, byte: 1 }).unwrap();
        assert_eq!(
            virtual_diff_renderer_position(&lines, converted),
            Some(VirtualTextPosition { row: 0, byte: 1 })
        );
    }

    #[test]
    fn virtual_side_by_side_preserves_both_source_lines_and_styles() {
        let source = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -10,1 +10,1 @@\n- job: old │ literal\n+ job: new │ literal\n";
        let render = side_by_side_diff_render(&diff_display_text(source));
        let lines = side_by_side_virtual_lines(source, &render);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].old_source_line, Some(4));
        assert_eq!(lines[1].new_source_line, Some(5));
        assert_eq!(lines[1].style, Some(DiffLineStyle::Removal));
        assert_eq!(lines[1].right_style, Some(DiffLineStyle::Addition));
        assert_eq!(lines[1].split_at, render.lines[1].split_at);
        assert!(
            lines[1]
                .split_at
                .is_some_and(|split_at| split_at < lines[1].text.len())
        );
        assert_ne!(
            lines[1].split_at,
            lines[1].text.find(" │ ").map(|index| index + " │ ".len())
        );
        assert_eq!(virtual_diff_selected_source_lines(&lines, &[1]), [4, 5]);
        assert!(!should_use_virtual_formatted_diff(
            DiffRenderer::Auto,
            1024,
            false
        ));
        assert!(should_use_virtual_formatted_diff(
            DiffRenderer::Auto,
            1025,
            false
        ));
        assert!(!should_use_virtual_formatted_diff(
            DiffRenderer::Auto,
            4096,
            true
        ));
        assert!(should_use_virtual_formatted_diff(
            DiffRenderer::Auto,
            4097,
            true
        ));
        assert!(!should_use_virtual_formatted_diff(
            DiffRenderer::Rtf,
            10_000,
            true
        ));
    }

    #[test]
    fn direct_virtual_side_by_side_matches_rendered_rows_without_rich_edit_work() {
        let changes = (0..300)
            .map(|index| {
                format!(
                    "- old value {index}: with a tab\tat the end\n+ new value {index}: with a tab\tat the end\n"
                )
            })
            .collect::<String>();
        let source =
            format!("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,300 +1,300 @@\n{changes}");
        let display = diff_display_text(&source);
        let render = side_by_side_diff_render_with_tab_size(&display, 4);
        let through_render = side_by_side_virtual_lines(&source, &render);
        let direct = side_by_side_virtual_lines_direct(&source, &display, 4);
        assert_eq!(direct.len(), through_render.len());
        for (direct, through_render) in direct.iter().zip(&through_render) {
            assert_eq!(direct.text, through_render.text);
            assert_eq!(direct.style, through_render.style);
            assert_eq!(direct.right_style, through_render.right_style);
            assert_eq!(direct.split_at, through_render.split_at);
            assert_eq!(direct.old_source_line, through_render.old_source_line);
            assert_eq!(direct.new_source_line, through_render.new_source_line);
        }
        assert_eq!(direct[1].inline_change, Some((8, 11)));
        assert_eq!(
            direct[1].right_inline_change,
            direct[1].split_at.map(|split| (split + 8, split + 11))
        );
        assert!(guaranteed_side_by_side_virtual(&display, 128));
        assert!(!guaranteed_side_by_side_virtual(&display, 300));
    }

    #[test]
    fn virtual_diff_source_offset_preserves_file_headers() {
        let source = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-old\n+new\n";
        let offset = source
            .lines()
            .position(|line| line.starts_with("@@ "))
            .unwrap_or(0);
        assert_eq!(offset, 3);
        assert_eq!(diff_hunk_patch(source, 0).unwrap(), source);
        assert_eq!(
            diff_position_at_source_line(source, offset),
            Some(DiffPosition {
                hunk_index: Some(0),
                change: None,
            })
        );
    }

    #[test]
    fn virtual_unified_diff_rows_match_text_styles_gutters_and_offsets() {
        let source = concat!(
            "diff --git a/a b/a\n",
            "--- a/a\n",
            "+++ b/a\n",
            "@@ -10,3 +20,4 @@\n",
            " keep\n",
            "-same old\n",
            "+same new\n",
            "+extra\n",
            "\\ No newline at end of file\n",
        );
        let rows = virtual_unified_diff_lines(source);
        assert_eq!(rows.len(), 6);
        assert_eq!(
            rows.iter()
                .map(|row| row.gutter.as_str())
                .collect::<Vec<_>>(),
            diff_line_numbers(diff_display_slice(source))
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
        );
        assert_eq!(rows[0].style, Some(DiffLineStyle::Hunk));
        assert_eq!(rows[2].style, Some(DiffLineStyle::Removal));
        assert_eq!(rows[3].style, Some(DiffLineStyle::Addition));
        assert_eq!(rows[2].inline_change, Some((6, 9)));
        assert_eq!(rows[3].inline_change, Some((6, 9)));
        assert_eq!(rows[4].inline_change, None);
        assert_eq!(rows[1].old_source_line, Some(4));
        assert_eq!(rows[5].new_source_line, Some(8));
    }

    #[test]
    fn virtual_diff_activation_and_search_are_case_insensitive() {
        assert!(!should_use_virtual_diff(
            DiffRenderer::Auto,
            true,
            300 * 1024
        ));
        assert!(!should_use_virtual_diff(
            DiffRenderer::Auto,
            false,
            256 * 1024
        ));
        assert!(should_use_virtual_diff(
            DiffRenderer::Auto,
            false,
            256 * 1024 + 1
        ));
        assert!(should_use_virtual_diff(DiffRenderer::Virtual, true, 1));
        assert!(!should_use_virtual_diff(
            DiffRenderer::Rtf,
            false,
            300 * 1024
        ));
        assert_eq!(DiffRenderer::Auto.next(), DiffRenderer::Rtf);
        assert_eq!(DiffRenderer::Rtf.next(), DiffRenderer::Virtual);
        assert_eq!(DiffRenderer::Virtual.next(), DiffRenderer::Auto);
        assert!(is_large_diff_loaded_status(
            "Large diff loaded with 30001 virtual rows. Select rows for copy or partial staging."
        ));
        assert!(!is_large_diff_loaded_status("Diff loaded."));
        let lines = ["one", "Two", "three TWO"]
            .into_iter()
            .enumerate()
            .map(|(source_line, text)| VirtualDiffLine {
                text: text.to_owned(),
                gutter: String::new(),
                style: None,
                right_style: None,
                inline_change: None,
                right_inline_change: None,
                split_at: None,
                old_source_line: Some(source_line),
                new_source_line: Some(source_line),
            })
            .collect::<Vec<_>>();
        assert_eq!(virtual_diff_search_matches(&lines, "two"), [1, 2]);
        assert_eq!(
            virtual_diff_search_occurrences(&lines, "two"),
            [(1, 0, 3), (2, 6, 9)]
        );
        assert_eq!(virtual_diff_line_match_ranges("ß and SS", "ss"), [7..9]);
        assert_eq!(
            nearest_diff_map_position(&[2, 50, 90], 100, 48, 100),
            Some(50)
        );
        assert_eq!(
            nearest_diff_map_position(&[2, 50, 90], 100, 1, 100),
            Some(2)
        );
        assert!(nearest_diff_map_position(&[], 100, 50, 100).is_none());
    }

    #[test]
    fn virtual_diff_metrics_scale_with_dpi_and_font() {
        assert_eq!(virtual_diff_row_height(14), 18);
        assert_eq!(virtual_diff_row_height(31), 31);
        assert_eq!(virtual_diff_gutter_width(96, 80), 105);
        assert_eq!(virtual_diff_gutter_width(192, 160), 210);
        assert_eq!(virtual_diff_gutter_width(96, 130), 145);
    }

    #[test]
    fn full_diff_source_keeps_headers_for_partial_operations() {
        let full = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-old\n+new\n";
        assert_eq!(diff_display_text(full), "@@ -1 +1 @@\n-old\n+new\n");
        assert!(diff_hunk_patch(full, 0).unwrap().starts_with("diff --git"));
    }

    #[test]
    fn search_match_selection_includes_current_row_for_new_query() {
        let matches = [(0, 1), (5, 1), (10, 1)];
        let choose = |previous, skip_current, caret| {
            if previous {
                matches
                    .iter()
                    .rposition(|(offset, _)| {
                        if skip_current {
                            *offset < caret
                        } else {
                            *offset <= caret
                        }
                    })
                    .unwrap_or(matches.len() - 1)
            } else {
                matches
                    .iter()
                    .position(|(offset, _)| {
                        if skip_current {
                            *offset > caret
                        } else {
                            *offset >= caret
                        }
                    })
                    .unwrap_or(0)
            }
        };
        assert_eq!(choose(false, false, 5), 1);
        assert_eq!(choose(false, true, 5), 2);
        assert_eq!(choose(true, false, 5), 1);
        assert_eq!(choose(true, true, 5), 0);
    }

    #[test]
    fn side_by_side_diff_pairs_replacements_and_preserves_source_lines() {
        let render = side_by_side_diff_render(
            "@@ -10,3 +10,3 @@\n jobs:\n- job: FetchScripts\n+ job: FetchReports\n tail\n",
        );
        assert!(render.text.contains("FetchScripts"));
        assert!(render.text.contains(" │ "));
        assert!(render.text.contains("FetchReports"));
        assert_eq!(render.lines.len(), 4);
        assert_eq!(render.lines[2].old_source_line, Some(2));
        assert_eq!(render.lines[2].new_source_line, Some(3));
        assert_eq!(
            render
                .formats
                .iter()
                .filter(|(_, _, style)| {
                    matches!(style, DiffLineStyle::Removal | DiffLineStyle::Addition)
                })
                .count(),
            2
        );
        assert_eq!(
            diff_changes_at_source_lines(
                "@@ -10,3 +10,3 @@\n jobs:\n- job: FetchScripts\n+ job: FetchReports\n tail\n",
                [2],
            )
            .into_iter()
            .map(|change| change.1)
            .collect::<Vec<_>>(),
            ["- job: FetchScripts".to_owned()]
        );
    }

    #[test]
    fn side_by_side_diff_only_highlights_inserted_suffix() {
        let render = side_by_side_diff_render(
            "@@ -11,2 +11,2 @@\n- job:\n+ job: FetchScripts\n workspace:\n",
        );
        assert_eq!(
            render
                .formats
                .iter()
                .filter(|(_, _, style)| *style == DiffLineStyle::Removal)
                .count(),
            0
        );
        let additions = render
            .formats
            .iter()
            .filter(|(_, _, style)| *style == DiffLineStyle::Addition)
            .collect::<Vec<_>>();
        assert_eq!(additions.len(), 1);
        let (start, end, _) = *additions[0];
        let highlighted = String::from_utf16(
            &render
                .text
                .encode_utf16()
                .skip(start)
                .take(end - start)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(highlighted, " FetchScripts");
    }

    #[test]
    fn rendered_diff_format_ranges_remain_lf_based_for_rich_edit() {
        let render =
            side_by_side_diff_render("@@ -1,2 +1,2 @@\n job:\n-old\n+new value\n context\n");
        let second_line_start = render
            .text
            .split_inclusive('\n')
            .take(2)
            .map(|line| line.encode_utf16().count())
            .sum::<usize>();
        assert!(render.formats.iter().any(
            |(start, _, style)| *style == DiffLineStyle::Removal && *start >= second_line_start
        ));
    }

    #[test]
    fn unified_diff_only_highlights_inserted_suffix() {
        let render = unified_diff_render("@@ -1 +1 @@\n- job:\n+ job: FetchScripts\n");
        assert!(
            !render
                .formats
                .iter()
                .any(|(_, _, style)| *style == DiffLineStyle::Removal)
        );
        let addition = render
            .formats
            .iter()
            .find(|(_, _, style)| *style == DiffLineStyle::Addition)
            .unwrap();
        let highlighted = String::from_utf16(
            &render
                .text
                .encode_utf16()
                .skip(addition.0)
                .take(addition.1 - addition.0)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(highlighted, " FetchScripts");
    }

    #[test]
    fn side_by_side_diff_does_not_pair_unrelated_change_lines() {
        let render = side_by_side_diff_render(
            "@@ -20,4 +20,6 @@\n-old unrelated setting\n+new unrelated setting\n+name: FetchScripts\n+enabled: true\n",
        );
        assert_eq!(render.lines.len(), 4);
        assert_eq!(render.lines[1].old_source_line, Some(1));
        assert_eq!(render.lines[1].new_source_line, Some(2));
        assert_eq!(render.lines[2].old_source_line, None);
        assert_eq!(render.lines[2].new_source_line, Some(3));
    }

    #[test]
    fn diff_gutter_fits_eleven_columns_and_caps_on_narrow_panes() {
        let rect = |x, width| LayoutRect {
            x,
            y: 0,
            width,
            height: 100,
        };
        let mut rects = vec![
            (ID_DIFF_GUTTER, rect(100, 72)),
            (ID_DIFF_MAP, rect(988, 12)),
            (ID_DIFF, rect(172, 816)),
        ];
        fit_diff_gutter(&mut rects, 10, true);
        assert_eq!(rects[0].1, rect(100, 118));
        assert_eq!(rects[1].1, rect(988, 12));
        assert_eq!(rects[2].1, rect(218, 770));

        let mut narrow = vec![
            (ID_DIFF_GUTTER, rect(0, 72)),
            (ID_DIFF_MAP, rect(300, 12)),
            (ID_DIFF, rect(72, 228)),
        ];
        fit_diff_gutter(&mut narrow, 10, false);
        assert_eq!(narrow[0].1.width, 104);
        assert_eq!(narrow[2].1.x + narrow[2].1.width, 312);
    }

    #[test]
    fn diff_navigation_visits_each_change_block_and_wraps() {
        let text = "header\n@@ -1,4 +1,5 @@\n-old\n+new\n+extra\n context\n-tail\n+end\n@@ -10 +12 @@\n-a\n+b\n";
        assert_eq!(diff_change_block_positions(text), vec![2, 6, 9]);
        assert_eq!(target_diff_change_line(text, 0, true), Some(2));
        assert_eq!(target_diff_change_line(text, 2, true), Some(6));
        assert_eq!(target_diff_change_line(text, 6, true), Some(9));
        assert_eq!(target_diff_change_line(text, 9, true), Some(2));
        assert_eq!(target_diff_change_line(text, 0, false), Some(9));
        assert_eq!(target_diff_change_line(text, 6, false), Some(2));
    }

    #[test]
    fn diff_navigation_ignores_header_markers_and_empty_previews() {
        let text = "--- a/file\n+++ b/file\n@@ -1 +1 @@\n context\n";
        assert!(diff_change_block_positions(text).is_empty());
        assert_eq!(target_diff_change_line(text, 0, true), None);
        assert_eq!(
            target_diff_change_line("No diff for this selection.", 0, false),
            None
        );
    }

    #[test]
    fn main_layout_preserves_three_rows_in_both_file_lists() {
        let hidden: Vec<u16> = MENU_ONLY_CONTROLS
            .into_iter()
            .chain(CONFLICT_CONTROLS)
            .chain(COMPACT_MENU_CONTROLS)
            .chain(INTERNAL_TOOLBAR_CONTROLS)
            .chain([
                ID_HISTORY_LABEL,
                ID_HISTORY_LIST,
                ID_STORY_TITLE,
                ID_STORY_DETAILS,
                ID_STORY_REFRESH,
            ])
            .filter(|id| !matches!(*id, ID_BRANCH_LABEL | ID_BRANCH_LIST))
            .collect();
        let metrics = LayoutMetrics::from_line_height(22);
        let layout = main_layout(
            1600,
            900,
            metrics,
            Some(GuiPaneGeometry {
                file_column: 320,
                staged_height: 1,
            }),
            &|_| 100,
            &|id| !hidden.contains(&id),
        );
        let unstaged = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_UNSTAGED_LIST)
            .unwrap()
            .1;
        let staged = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_STAGED_LIST)
            .unwrap()
            .1;
        assert!(unstaged.height >= file_list_row_height(metrics.line) * 3);
        assert!(staged.height >= file_list_row_height(metrics.line) * 3);
    }

    #[test]
    fn main_layout_keeps_twenty_percent_file_column_floor() {
        let shown = |id: u16| !INTERNAL_TOOLBAR_CONTROLS.contains(&id);
        for (width, restored, minimum) in [(1600, 300, 320), (1920, 300, 384), (800, 100, 300)] {
            let layout = main_layout(
                width,
                900,
                LayoutMetrics::from_line_height(22),
                Some(GuiPaneGeometry {
                    file_column: restored,
                    staged_height: 120,
                }),
                &|_| 80,
                &shown,
            );
            assert_eq!(layout.bounds.min_column, minimum);
            assert!(layout.panes.file_column >= minimum);
            let unstaged = layout
                .rects
                .iter()
                .find(|(id, _)| *id == ID_UNSTAGED_LIST)
                .unwrap()
                .1;
            let diff = layout
                .rects
                .iter()
                .find(|(id, _)| *id == ID_DIFF)
                .unwrap()
                .1;
            assert_eq!(unstaged.x + unstaged.width, layout.panes.file_column - 2);
            assert!(diff.x >= layout.panes.file_column + 3);
        }
    }

    #[test]
    fn main_layout_keeps_story_row_and_file_column_cap_at_narrow_width() {
        let shown = |id: u16| {
            !INTERNAL_TOOLBAR_CONTROLS.contains(&id)
                && !MENU_ONLY_CONTROLS.contains(&id)
                && !CONFLICT_CONTROLS.contains(&id)
        };
        let layout = main_layout(
            800,
            760,
            LayoutMetrics::from_line_height(22),
            Some(GuiPaneGeometry {
                file_column: 700,
                staged_height: 120,
            }),
            &|id| match id {
                ID_STORY_DETAILS | ID_STORY_REFRESH => 72,
                _ => 100,
            },
            &shown,
        );
        assert_eq!(layout.bounds.max_column, 300);
        assert_eq!(layout.panes.file_column, 300);
        let staged = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_STAGED_LIST)
            .unwrap()
            .1;
        assert_eq!(staged.y + staged.height, layout.bounds.file_content_bottom);
        let story: Vec<_> = [ID_STORY_TITLE, ID_STORY_DETAILS, ID_STORY_REFRESH]
            .into_iter()
            .map(|id| {
                *layout
                    .rects
                    .iter()
                    .find(|(control_id, _)| *control_id == id)
                    .unwrap_or_else(|| panic!("missing story control {id}"))
            })
            .map(|(_, rect)| rect)
            .collect();
        assert!(
            story
                .iter()
                .all(|rect| rect.x >= 8 && rect.x + rect.width <= 792)
        );
        assert!(story[0].x + story[0].width <= story[1].x);
        assert!(story[1].x + story[1].width <= story[2].x);
        let path = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_REPOSITORY_PATH)
            .unwrap()
            .1;
        assert!(
            story[0].y > path.y,
            "narrow layout must keep a separate story row"
        );
    }

    #[test]
    fn main_layout_shares_tcl_repository_branch_header_row() {
        let shown = |id: u16| {
            !INTERNAL_TOOLBAR_CONTROLS.contains(&id)
                || matches!(id, ID_BRANCH_LABEL | ID_BRANCH_VALUE)
        };
        let layout = main_layout(
            1200,
            800,
            LayoutMetrics::from_line_height(22),
            None,
            &|id| match id {
                ID_BRANCH_LABEL => 130,
                _ => 100,
            },
            &shown,
        );
        let rect = |id| {
            layout
                .rects
                .iter()
                .find(|(control_id, _)| *control_id == id)
                .unwrap()
                .1
        };
        let path = rect(ID_REPOSITORY_PATH);
        let branch_label = rect(ID_BRANCH_LABEL);
        let branch_value = rect(ID_BRANCH_VALUE);
        let tabs = rect(ID_REPOSITORY_TABS);
        assert!(
            tabs.y + tabs.height < path.y,
            "separator must not overlap metadata"
        );
        let rescan = rect(ID_RESCAN_ALL);
        assert!(rescan.y + rescan.height <= tabs.y + tabs.height);
        assert_eq!(path.y, branch_label.y);
        assert_eq!(path.y, branch_value.y);
        let story = rect(ID_STORY_TITLE);
        assert_eq!(path.y, story.y);
        assert!(branch_value.x + branch_value.width <= story.x);
        assert!(path.x + path.width < branch_label.x);
        assert!(branch_label.x + branch_label.width <= branch_value.x);
    }

    #[test]
    fn diff_focus_tracks_the_active_renderer() {
        let rich: Handle = std::ptr::without_provenance_mut(1);
        let virtual_list: Handle = std::ptr::without_provenance_mut(2);
        assert_eq!(active_diff_control(rich, virtual_list, false), rich);
        assert_eq!(active_diff_control(rich, virtual_list, true), virtual_list);
    }

    #[test]
    fn main_layout_packs_tcl_action_buttons_without_gaps() {
        let shown = |id: u16| {
            matches!(
                id,
                ID_REPOSITORY_TABS
                    | ID_REPOSITORY_PATH
                    | ID_BRANCH_LABEL
                    | ID_BRANCH_VALUE
                    | ID_STAGED_LABEL
                    | ID_STAGED_LIST
                    | ID_UNSTAGED_LABEL
                    | ID_UNSTAGED_LIST
                    | ID_DIFF
                    | ID_DIFF_HEADER_STATUS
                    | ID_COMMIT_MESSAGE
                    | ID_COMMIT_LABEL
                    | ID_AMEND_CHECK
                    | ID_STATUS
                    | ID_BUSY_PROGRESS
                    | ID_REFRESH
                    | ID_STAGE_ALL
                    | ID_SIGN_OFF
                    | ID_COMMIT
                    | ID_PUSH_DIALOG
            )
        };
        let layout = main_layout(
            1200,
            800,
            LayoutMetrics::from_line_height(24),
            None,
            &|_| 100,
            &shown,
        );
        let rect = |id| {
            layout
                .rects
                .iter()
                .find(|(control_id, _)| *control_id == id)
                .unwrap()
                .1
        };
        let refresh = rect(ID_REFRESH);
        let stage = rect(ID_STAGE_ALL);
        let sign_off = rect(ID_SIGN_OFF);
        let push = rect(ID_PUSH_DIALOG);
        let commit_message = rect(ID_COMMIT_MESSAGE);
        assert_eq!(refresh.y + refresh.height, stage.y);
        assert_eq!(stage.y + stage.height, sign_off.y);
        assert_eq!(push.x + push.width, commit_message.x);
        assert_eq!(rect(ID_UNSTAGED_LABEL).y, rect(ID_DIFF_HEADER_STATUS).y);
    }

    #[test]
    fn file_list_split_favors_populated_list_and_keeps_three_rows() {
        let split = file_list_split_height(500, 6, 0, 20);
        assert!(split > 250);
        assert!(500 - split >= 60);
        assert_eq!(file_list_split_height(500, 0, 0, 20), 250);
        let nested_children = file_list_split_height(500, 1, 8, 20);
        assert!(
            500 - nested_children > nested_children / 3,
            "displayed nested rows should give the staged pane more height"
        );
    }

    #[test]
    fn file_list_rows_match_ui_text_without_excess_padding() {
        assert_eq!(file_list_row_height(16), 20);
        assert_eq!(file_list_row_height(30), 34);
        assert_eq!(file_list_row_height(1), 12);
    }

    #[test]
    fn file_list_icons_match_tcl_bitmap_dimensions() {
        assert_eq!((TCL_FILE_ICON_WIDTH, TCL_FILE_ICON_HEIGHT), (14, 15));
        assert_eq!(file_list_horizontal_extent(100, 96), 129);
        assert_eq!(file_list_horizontal_extent(100, 144), 144);
        assert_eq!(file_list_selection_colors(true), (0x00c5_6a00, 0x00ff_ffff));
        assert_eq!(
            file_list_selection_colors(false),
            (0x00d3_d3_d3, 0x0000_0000)
        );
        assert_eq!(file_list_icon_left(8, false, 96), 13);
        assert_eq!(file_list_icon_left(8, true, 96), 31);
        assert_eq!(file_list_icon_left(8, false, 192), 18);
        assert_eq!(dpi_scale(14, 144), 21);
        assert!(!tcl_framed_control(ID_DIFF));
        assert!(tcl_framed_control(ID_COMMIT_MESSAGE));
        assert!(!tcl_framed_control(ID_UNSTAGED_LIST));
        assert!(!tcl_framed_control(ID_STAGED_LIST));
        assert!(!tcl_framed_control(ID_DIFF_HEADER_PATH));
    }

    #[test]
    fn commit_editor_width_uses_configured_columns_and_available_space() {
        assert_eq!(commit_editor_width(75, 12, 1600), 916);
        assert_eq!(commit_editor_width(99, 20, 900), 900);
        assert_eq!(commit_editor_width(0, 12, 900), 900);
        assert_eq!(commit_editor_width(1, 2, 200), 24);
    }

    #[test]
    fn commit_header_tracks_the_editor_width() {
        let (label, amend) = commit_header_rects(
            LayoutRect {
                x: 240,
                y: 500,
                width: 735,
                height: 216,
            },
            24,
            170,
            8,
        );
        assert_eq!(label.x, 240);
        assert_eq!(label.y, 476);
        assert_eq!(label.width, 557);
        assert_eq!(amend.x, 805);
        assert_eq!(amend.x + amend.width, 975);
        assert_eq!(amend.y, 476);
    }

    #[test]
    fn main_layout_grows_with_font_without_overlap_or_overflow() {
        let hidden: Vec<u16> = MENU_ONLY_CONTROLS
            .into_iter()
            .chain(CONFLICT_CONTROLS)
            .chain(COMPACT_MENU_CONTROLS)
            .chain(INTERNAL_TOOLBAR_CONTROLS)
            .chain([
                ID_HISTORY_LABEL,
                ID_HISTORY_LIST,
                ID_STORY_TITLE,
                ID_STORY_DETAILS,
                ID_STORY_REFRESH,
            ])
            .filter(|id| !matches!(*id, ID_BRANCH_LABEL | ID_BRANCH_LIST))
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
            assert_eq!(button.height, line + 12);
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
        assert_eq!(
            layout.bounds.header_top,
            11 + LayoutMetrics::from_line_height(28).label * 2
                + LayoutMetrics::from_line_height(28).gap
        );
        let tabs = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_REPOSITORY_TABS)
            .unwrap()
            .1;
        assert_eq!(tabs.height, LayoutMetrics::from_line_height(28).line + 10);
        let label_height = LayoutMetrics::from_line_height(28).label;
        let path = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_DIFF_HEADER_PATH)
            .unwrap()
            .1;
        assert_eq!(path.height, label_height);
        for id in [
            ID_DIFF_RENDERER,
            ID_DIFF_SIDE_BY_SIDE,
            ID_DIFF_PREVIOUS,
            ID_DIFF_NEXT,
        ] {
            let button = layout
                .rects
                .iter()
                .find(|(control, _)| *control == id)
                .unwrap()
                .1;
            assert_eq!(button.y, path.y + 2);
            assert_eq!(button.height, label_height - 4);
        }
        assert!(layout.rects.iter().any(|(id, _)| *id == ID_BRANCH_VALUE));
        assert!(!layout.rects.iter().any(|(id, _)| *id == ID_BRANCH_LIST));
        assert!(layout.panes.file_column >= 300);
        let stage_changed = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_STAGE_ALL)
            .unwrap()
            .1;
        assert!(stage_changed.width >= 28 * 9 / 2 + 28);
        let commit_message = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_COMMIT_MESSAGE)
            .unwrap()
            .1;
        assert!(
            commit_message.height >= 28 * 9,
            "commit editor should show Tcl's nine text lines: {commit_message:?}"
        );
        let mut split_font_metrics = LayoutMetrics::from_line_height(28);
        split_font_metrics.commit_line = 16;
        let split_font_layout = main_layout(
            1600,
            800,
            split_font_metrics,
            None,
            &|_| 28 * 9 / 2,
            &|id| !hidden.contains(&id),
        );
        let split_font_commit = split_font_layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_COMMIT_MESSAGE)
            .unwrap()
            .1;
        assert!(split_font_commit.height >= 16 * 9);
        assert!(split_font_commit.height < commit_message.height);
        assert!(
            commit_message.x >= layout.panes.file_column + 4,
            "Tcl keeps the commit area in the right pane: {commit_message:?}"
        );
        let push = layout
            .rects
            .iter()
            .find(|(id, _)| *id == ID_PUSH_DIALOG)
            .unwrap()
            .1;
        assert!(push.y + push.height <= commit_message.y + commit_message.height);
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
        let repository_items = main_menu_items()[0].1;
        assert_eq!(
            repository_items[0],
            ("Open Repository in New Tab...", ID_OPEN_REPOSITORY)
        );
        let mut ids: Vec<u16> = main_menu_items()
            .iter()
            .flat_map(|(_, items)| items.iter().map(|&(_, id)| id))
            .filter(|&id| id != 0)
            .collect();
        for id in MENU_ONLY_CONTROLS.into_iter().chain(CONFLICT_CONTROLS) {
            assert!(ids.contains(&id), "control {id} is unreachable");
        }
        assert!(!PRIMARY_ACTIONS.contains(&ID_CHECK_SPELLING));
        assert_eq!(
            PRIMARY_ACTIONS,
            [
                ID_REFRESH,
                ID_STAGE_ALL,
                ID_SIGN_OFF,
                ID_COMMIT,
                ID_PUSH_DIALOG,
            ]
        );
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "a command appears in two menus");
    }

    #[test]
    fn main_menu_commands_have_one_command_route() {
        for (_, items) in main_menu_items() {
            for &(_, id) in items {
                if id == 0 {
                    continue;
                }
                assert!(
                    main_menu_command_has_direct_handler(id)
                        || main_control_command_is_routed(id, BN_CLICKED),
                    "menu command {id} has no handler"
                );
            }
        }
        assert!(!main_control_command_is_routed(
            RECENT_REPOSITORY_COMMAND_BASE,
            BN_CLICKED
        ));
        assert!(!main_control_command_is_routed(
            TOOL_MENU_COMMAND_BASE,
            BN_CLICKED
        ));
        assert!(main_menu_command_has_direct_handler(ID_SHOW_LAST_ERROR));
    }

    #[test]
    fn native_launch_options_parse_citool_and_reject_extra_forms() {
        let parse = |values: &[&str]| parse_run_options(values.iter().map(OsString::from)).unwrap();
        assert_eq!(
            parse(&["citool"]),
            RunOptions {
                repository_paths: Vec::new(),
                citool: true,
                amend: false,
            }
        );
        assert_eq!(
            parse(&["citool", "--amend", "C:\\repo"]),
            RunOptions {
                repository_paths: vec![PathBuf::from("C:\\repo")],
                citool: true,
                amend: true,
            }
        );
        assert_eq!(
            parse(&["C:\\repo"]),
            RunOptions {
                repository_paths: vec![PathBuf::from("C:\\repo")],
                citool: false,
                amend: false,
            }
        );
        assert!(parse_run_options(["citool", "--bad"].map(OsString::from)).is_err());
        assert!(parse_run_options(["citool", "one", "two"].map(OsString::from)).is_err());
        assert_eq!(
            parse(&["one", "two"]).repository_paths,
            vec![PathBuf::from("one"), PathBuf::from("two")]
        );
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
